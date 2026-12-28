use std::cell::RefCell;
use std::io::BufRead;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{AnyThread, MainThreadOnly, define_class, msg_send};
use objc2_core_bluetooth::*;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSData, NSDictionary, NSError, NSObjectProtocol, NSString,
};
use omniput_core::report::REPORT_MAP;

/// Name shown while another computer searches for Bluetooth devices.
const NAME: &str = "Omniput test";

/// macOS refuses the 16-bit form of the HID service (0x1812) with "UUID not
/// allowed", so every attribute is declared in its full 128-bit form.
fn sig(short: u16) -> Retained<CBUUID> {
    let text = format!("0000{short:04X}-0000-1000-8000-00805F9B34FB");
    unsafe { CBUUID::UUIDWithString(&NSString::from_str(&text)) }
}

/// Advertising has room only for the short form.
fn short(short: u16) -> Retained<CBUUID> {
    unsafe { CBUUID::UUIDWithString(&NSString::from_str(&format!("{short:04X}"))) }
}

const HID_SERVICE: u16 = 0x1812;
const BATTERY_SERVICE: u16 = 0x180F;
const DEVICE_INFO_SERVICE: u16 = 0x180A;
const HID_INFORMATION: u16 = 0x2A4A;
const REPORT_MAP_CHAR: u16 = 0x2A4B;
const HID_CONTROL_POINT: u16 = 0x2A4C;
const REPORT: u16 = 0x2A4D;
const PROTOCOL_MODE: u16 = 0x2A4E;
const BATTERY_LEVEL: u16 = 0x2A19;
const PNP_ID: u16 = 0x2A50;
const REPORT_REFERENCE: u16 = 0x2908;

/// One characteristic this program answers reads for.
struct Attr {
    characteristic: Retained<CBMutableCharacteristic>,
    name: &'static str,
    value: Vec<u8>,
}

/// Everything the Bluetooth callbacks need. It lives on the main thread,
/// where macOS delivers every callback.
struct State {
    manager: Retained<CBPeripheralManager>,
    attrs: Vec<Attr>,
    /// Services still to add, in order (macOS adds one at a time here).
    pending: Vec<(Retained<CBMutableService>, &'static str)>,
    keyboard: Option<Retained<CBMutableCharacteristic>>,
    mouse: Option<Retained<CBMutableCharacteristic>>,
    /// Reports macOS couldn't take yet; sent when it says it's ready.
    backlog: Vec<(Vec<u8>, Retained<CBMutableCharacteristic>, &'static str)>,
    built: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and this type has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OmniputSpikePeripheralDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl CBPeripheralManagerDelegate for Delegate {
        #[unsafe(method(peripheralManagerDidUpdateState:))]
        fn did_update_state(&self, manager: &CBPeripheralManager) {
            state_changed(manager);
        }

        #[unsafe(method(peripheralManager:didAddService:error:))]
        fn did_add_service(
            &self,
            _manager: &CBPeripheralManager,
            _service: &CBService,
            error: Option<&NSError>,
        ) {
            service_added(error);
        }

        #[unsafe(method(peripheralManagerDidStartAdvertising:error:))]
        fn did_start_advertising(&self, _manager: &CBPeripheralManager, error: Option<&NSError>) {
            advertising_started(error);
        }

        #[unsafe(method(peripheralManager:central:didSubscribeToCharacteristic:))]
        fn did_subscribe(
            &self,
            _manager: &CBPeripheralManager,
            central: &CBCentral,
            characteristic: &CBCharacteristic,
        ) {
            subscription(central, characteristic, true);
        }

        #[unsafe(method(peripheralManager:central:didUnsubscribeFromCharacteristic:))]
        fn did_unsubscribe(
            &self,
            _manager: &CBPeripheralManager,
            central: &CBCentral,
            characteristic: &CBCharacteristic,
        ) {
            subscription(central, characteristic, false);
        }

        #[unsafe(method(peripheralManager:didReceiveReadRequest:))]
        fn did_receive_read(&self, manager: &CBPeripheralManager, request: &CBATTRequest) {
            read_requested(manager, request);
        }

        #[unsafe(method(peripheralManager:didReceiveWriteRequests:))]
        fn did_receive_writes(
            &self,
            manager: &CBPeripheralManager,
            requests: &NSArray<CBATTRequest>,
        ) {
            writes_requested(manager, requests);
        }

        #[unsafe(method(peripheralManagerIsReadyToUpdateSubscribers:))]
        fn ready_to_update(&self, _manager: &CBPeripheralManager) {
            flush_backlog();
        }
    }
);

pub fn run() -> ! {
    println!("Omniput feasibility test: a Mac as a Bluetooth LE keyboard and mouse\n");
    let mtm = MainThreadMarker::new().expect("runs on the main thread");

    let auth = unsafe { CBManager::authorization_class() };
    println!(
        "[..] Bluetooth permission for this program: {}",
        describe_auth(auth)
    );

    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    let manager = unsafe {
        CBPeripheralManager::initWithDelegate_queue(
            CBPeripheralManager::alloc(),
            Some(ProtocolObject::from_ref(&*delegate)),
            None, // the main queue
        )
    };
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            manager,
            attrs: Vec::new(),
            pending: Vec::new(),
            keyboard: None,
            mouse: None,
            backlog: Vec::new(),
            built: false,
        })
    });
    // The manager holds its delegate weakly; keep ours for the whole run.
    std::mem::forget(delegate);

    std::thread::spawn(read_commands);
    dispatch2::dispatch_main()
}

fn describe_auth(a: CBManagerAuthorization) -> &'static str {
    match a {
        CBManagerAuthorization::AllowedAlways => "allowed",
        CBManagerAuthorization::NotDetermined => "not asked yet (macOS will ask now)",
        CBManagerAuthorization::Denied => "DENIED",
        CBManagerAuthorization::Restricted => "RESTRICTED",
        _ => "unknown",
    }
}

fn stop(message: &str) -> ! {
    eprintln!("\nSTOPPED: {message}");
    std::process::exit(1);
}

fn state_changed(manager: &CBPeripheralManager) {
    let state = unsafe { manager.state() };
    match state {
        CBManagerState::PoweredOn => {
            println!("[ok] Bluetooth is on and this program may use it.");
            if with_state(|s| std::mem::replace(&mut s.built, true)) == Some(false) {
                build_services();
            }
        }
        CBManagerState::PoweredOff => {
            println!("[!!] Bluetooth is off. Turn it on in System Settings > Bluetooth.")
        }
        CBManagerState::Unauthorized => stop(
            "macOS denied Bluetooth to this program. Allow your terminal app in \
             System Settings > Privacy & Security > Bluetooth, then run it again.",
        ),
        CBManagerState::Unsupported => {
            stop("This Mac's Bluetooth doesn't support acting as a Bluetooth LE device.")
        }
        CBManagerState::Resetting => println!("[..] Bluetooth is restarting."),
        _ => println!("[..] Bluetooth state: {}", state.0),
    }
}

/// Builds the HID, battery and device information services and queues them.
/// macOS reports a refused attribute by throwing an Objective-C exception,
/// which is caught here and shown.
fn build_services() {
    let built = objc2::exception::catch(std::panic::AssertUnwindSafe(build_services_inner));
    if let Err(e) = built {
        stop(&format!(
            "macOS refused one of the HID attributes while building the services: {}",
            e.map(|e| e.to_string())
                .unwrap_or_else(|| "unknown exception".into())
        ));
    }
    add_next_service();
}

fn build_services_inner() {
    with_state(|s| {
        // Plain reads are allowed only for Protocol Mode, which a computer
        // may read before pairing; everything else needs an encrypted link.
        let enc_read = CBAttributePermissions::ReadEncryptionRequired;
        let enc_rw = CBAttributePermissions::ReadEncryptionRequired
            | CBAttributePermissions::WriteEncryptionRequired;
        let plain_rw = CBAttributePermissions::Readable | CBAttributePermissions::Writeable;
        let read = CBCharacteristicProperties::Read;
        let notify = CBCharacteristicProperties::Read | CBCharacteristicProperties::Notify;

        // bcdHID 1.11, country 0, flags: normally connectable.
        let info = s.attr(
            HID_INFORMATION,
            read,
            enc_read,
            vec![0x11, 0x01, 0x00, 0x02],
            "HID information",
            None,
        );
        let map = s.attr(
            REPORT_MAP_CHAR,
            read,
            enc_read,
            REPORT_MAP.to_vec(),
            "report map",
            None,
        );
        let protocol = s.attr(
            PROTOCOL_MODE,
            read | CBCharacteristicProperties::WriteWithoutResponse,
            plain_rw,
            vec![0x01], // report protocol
            "protocol mode",
            None,
        );
        let control = s.attr(
            HID_CONTROL_POINT,
            CBCharacteristicProperties::WriteWithoutResponse,
            CBAttributePermissions::WriteEncryptionRequired,
            Vec::new(),
            "HID control point",
            None,
        );
        let keyboard = s.attr(
            REPORT,
            notify,
            enc_read,
            vec![0; 8],
            "keyboard report",
            Some([1, 1]),
        );
        let leds = s.attr(
            REPORT,
            read | CBCharacteristicProperties::Write
                | CBCharacteristicProperties::WriteWithoutResponse,
            enc_rw,
            vec![0],
            "keyboard lights",
            Some([1, 2]),
        );
        let mouse = s.attr(
            REPORT,
            notify,
            enc_read,
            vec![0; 4],
            "mouse report",
            Some([2, 1]),
        );
        s.keyboard = Some(keyboard.clone());
        s.mouse = Some(mouse.clone());
        let hid = service(
            HID_SERVICE,
            &[&info, &map, &protocol, &control, &keyboard, &leds, &mouse],
        );

        let level = s.attr(
            BATTERY_LEVEL,
            notify,
            enc_read,
            vec![100],
            "battery level",
            None,
        );
        let battery = service(BATTERY_SERVICE, &[&level]);

        // PnP ID: vendor ID source 2 (USB), vendor 0, product 0, version 1.00.
        // Zeros say "no registered vendor" rather than borrowing anyone's IDs.
        let pnp = s.attr(
            PNP_ID,
            read,
            enc_read,
            vec![0x02, 0, 0, 0, 0, 0x00, 0x01],
            "device ID",
            None,
        );
        let device_info = service(DEVICE_INFO_SERVICE, &[&pnp]);

        s.pending = vec![
            (device_info, "Device information service (0x180A)"),
            (battery, "Battery service (0x180F)"),
            (hid, "HID service (0x1812)"),
        ];
    });
}

impl State {
    fn attr(
        &mut self,
        uuid: u16,
        properties: CBCharacteristicProperties,
        permissions: CBAttributePermissions,
        value: Vec<u8>,
        name: &'static str,
        report_reference: Option<[u8; 2]>,
    ) -> Retained<CBMutableCharacteristic> {
        // A nil value makes macOS ask this program on every read, so values
        // are answered in read_requested.
        let characteristic = unsafe {
            CBMutableCharacteristic::initWithType_properties_value_permissions(
                CBMutableCharacteristic::alloc(),
                &sig(uuid),
                properties,
                None,
                permissions,
            )
        };
        if let Some([id, kind]) = report_reference {
            let data = NSData::with_bytes(&[id, kind]);
            let descriptor = unsafe {
                CBMutableDescriptor::initWithType_value(
                    CBMutableDescriptor::alloc(),
                    &sig(REPORT_REFERENCE),
                    Some(&data as &AnyObject),
                )
            };
            let list = NSArray::from_retained_slice(&[Retained::into_super(descriptor)]);
            unsafe { characteristic.setDescriptors(Some(&list)) };
        }
        self.attrs.push(Attr {
            characteristic: characteristic.clone(),
            name,
            value,
        });
        characteristic
    }
}

fn service(uuid: u16, characteristics: &[&CBMutableCharacteristic]) -> Retained<CBMutableService> {
    let service = unsafe {
        CBMutableService::initWithType_primary(CBMutableService::alloc(), &sig(uuid), true)
    };
    let list: Vec<&CBCharacteristic> = characteristics.iter().map(|c| &***c).collect();
    unsafe { service.setCharacteristics(Some(&NSArray::from_slice(&list))) };
    service
}

fn add_next_service() {
    let next = with_state(|s| {
        s.pending
            .last()
            .map(|(svc, _)| (s.manager.clone(), svc.clone()))
    });
    match next.flatten() {
        Some((manager, service)) => unsafe { manager.addService(&service) },
        None => start_advertising(),
    }
}

fn service_added(error: Option<&NSError>) {
    let Some((_, name)) = with_state(|s| s.pending.pop()).flatten() else {
        return;
    };
    match error {
        None => println!("[ok] {name} published: macOS allows it."),
        Some(e) if name.starts_with("HID") => stop(&format!(
            "macOS refused the {name}: {} (code {}).\n\
             This is the main question of this test: it means a Mac app can't act \
             as a Bluetooth keyboard this way.",
            e.localizedDescription(),
            e.code()
        )),
        Some(e) => println!(
            "[!!] {name} refused: {} (code {}). Continuing without it.",
            e.localizedDescription(),
            e.code()
        ),
    }
    add_next_service();
}

fn start_advertising() {
    with_state(|s| {
        let name = NSString::from_str(NAME);
        let uuids = NSArray::from_retained_slice(&[short(HID_SERVICE)]);
        let data: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(
            &[unsafe { CBAdvertisementDataLocalNameKey }, unsafe {
                CBAdvertisementDataServiceUUIDsKey
            }],
            &[&*name as &AnyObject, &*uuids as &AnyObject],
        );
        unsafe { s.manager.startAdvertising(Some(&data)) };
    });
}

fn advertising_started(error: Option<&NSError>) {
    if let Some(e) = error {
        stop(&format!(
            "macOS wouldn't advertise: {} (code {}).",
            e.localizedDescription(),
            e.code()
        ));
    }
    println!(
        "[ok] Advertising as \"{NAME}\".\n\n\
         Now, on the OTHER computer, add a Bluetooth device and choose \"{NAME}\" (or this\n\
         Mac's name). Accept any pairing prompt on both computers.\n\
         \n\
         Commands here:  Enter = type \"a\"   m + Enter = move the pointer right   q + Enter = quit\n"
    );
}

fn subscription(central: &CBCentral, characteristic: &CBCharacteristic, on: bool) {
    let who = unsafe { central.identifier() }.UUIDString();
    let name = with_state(|s| name_of(s, characteristic))
        .flatten()
        .unwrap_or("unknown");
    if on {
        println!("\n[ok] Computer {who} subscribed to the {name}.");
        if name == "keyboard report" {
            println!(
                "     Put the cursor in a text editor on it, then press Enter here to type \"a\"."
            );
        }
    } else {
        println!("\n[..] Computer {who} unsubscribed from the {name}.");
    }
}

fn name_of(s: &State, c: &CBCharacteristic) -> Option<&'static str> {
    find(s, c).map(|a| a.name)
}

/// The attribute macOS asks about: the same object this program created,
/// or else the first with the same UUID.
fn find<'a>(s: &'a State, c: &CBCharacteristic) -> Option<&'a Attr> {
    let same = |a: &&Attr| std::ptr::eq(&**a.characteristic as &CBCharacteristic, c);
    let uuid = unsafe { c.UUID() };
    s.attrs.iter().find(same).or_else(|| {
        s.attrs
            .iter()
            .find(|a| unsafe { a.characteristic.UUID() } == uuid)
    })
}

fn read_requested(manager: &CBPeripheralManager, request: &CBATTRequest) {
    let characteristic = unsafe { request.characteristic() };
    let offset = unsafe { request.offset() };
    let found =
        with_state(|s| find(s, &characteristic).map(|a| (a.name, a.value.clone()))).flatten();
    let result = match found {
        Some((name, value)) if offset <= value.len() => {
            unsafe { request.setValue(Some(&NSData::with_bytes(&value[offset..]))) };
            if offset == 0 {
                println!("[..] The other computer read the {name}.");
            }
            CBATTError::Success
        }
        Some(_) => CBATTError::InvalidOffset,
        None => CBATTError::AttributeNotFound,
    };
    unsafe { manager.respondToRequest_withResult(request, result) };
}

fn writes_requested(manager: &CBPeripheralManager, requests: &NSArray<CBATTRequest>) {
    for request in requests.iter() {
        let characteristic = unsafe { request.characteristic() };
        let name = with_state(|s| name_of(s, &characteristic))
            .flatten()
            .unwrap_or("unknown");
        let bytes = unsafe { request.value() }
            .map(|d| d.to_vec())
            .unwrap_or_default();
        let text = match (name, bytes.first()) {
            ("HID control point", Some(0)) => "suspend".to_string(),
            ("HID control point", Some(1)) => "exit suspend".to_string(),
            _ => format!("{bytes:02x?}"),
        };
        println!("[..] {name}: {text}");
    }
    // One answer covers the whole batch.
    if let Some(first) = requests.firstObject() {
        unsafe { manager.respondToRequest_withResult(&first, CBATTError::Success) };
    }
}

/// Sends a report to every subscribed computer, or keeps it for later when
/// macOS's send queue is full.
fn send(report: Vec<u8>, mouse: bool, what: &'static str) {
    with_state(|s| {
        let target = if mouse { &s.mouse } else { &s.keyboard };
        let Some(c) = target.clone() else {
            println!("Not ready yet: the services aren't published.");
            return;
        };
        let subscribed = unsafe { c.subscribedCentrals() }
            .map(|l| l.count())
            .unwrap_or(0);
        if subscribed == 0 {
            println!("No computer has subscribed yet. Pair the other computer first.");
            return;
        }
        if !s.backlog.is_empty() {
            s.backlog.push((report, c, what));
            return;
        }
        let data = NSData::with_bytes(&report);
        if unsafe {
            s.manager
                .updateValue_forCharacteristic_onSubscribedCentrals(&data, &c, None)
        } {
            println!("[..] {what}: sent to {subscribed} computer(s)");
        } else {
            println!("[..] {what}: macOS's queue is full, sending when it's ready");
            s.backlog.push((report, c, what));
        }
    });
}

fn flush_backlog() {
    with_state(|s| {
        while let Some((report, c, what)) = s.backlog.first().cloned() {
            let data = NSData::with_bytes(&report);
            if !unsafe {
                s.manager
                    .updateValue_forCharacteristic_onSubscribedCentrals(&data, &c, None)
            } {
                return;
            }
            println!("[..] {what}: sent");
            s.backlog.remove(0);
        }
    });
}

/// Reads commands from this program's own window on a separate thread and
/// hands them to the main thread, where all Bluetooth calls happen.
fn read_commands() {
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let command = line.trim().to_string();
        DispatchQueue::main().exec_async(move || match command.as_str() {
            "q" => {
                with_state(|s| unsafe { s.manager.stopAdvertising() });
                println!("Stopped advertising.");
                std::process::exit(0);
            }
            "m" => {
                for _ in 0..5 {
                    send(vec![0, 40, 0, 0], true, "mouse move");
                }
            }
            "" => {
                send(vec![0, 0, 0x04, 0, 0, 0, 0, 0], false, "press a");
                send(vec![0; 8], false, "release");
            }
            other => println!("Unknown command {other:?}. Enter, m or q."),
        });
    }
}
