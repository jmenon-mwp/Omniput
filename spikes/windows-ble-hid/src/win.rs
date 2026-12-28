use std::io::BufRead;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use omniput_core::report::REPORT_MAP;
use windows::Devices::Bluetooth::GenericAttributeProfile::*;
use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothError};
use windows::Devices::Radios::RadioState;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataWriter, IBuffer};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, Ref};

type Result<T> = std::result::Result<T, String>;

/// Every characteristic and descriptor needs an encrypted (paired) link.
const PROTECTION: GattProtectionLevel = GattProtectionLevel::EncryptionRequired;

const HID_SERVICE: u16 = 0x1812;
const BATTERY_SERVICE: u16 = 0x180F;
const HID_INFORMATION: u16 = 0x2A4A;
const REPORT_MAP_CHAR: u16 = 0x2A4B;
const HID_CONTROL_POINT: u16 = 0x2A4C;
const REPORT: u16 = 0x2A4D;
const PROTOCOL_MODE: u16 = 0x2A4E;
const BATTERY_LEVEL: u16 = 0x2A19;
const REPORT_REFERENCE: u16 = 0x2908;

/// 16-bit Bluetooth SIG UUID to a full GUID.
fn uuid16(short: u16) -> GUID {
    GUID::from_u128(0x0000_0000_0000_1000_8000_0080_5F9B_34FB | ((short as u128) << 96))
}

fn buffer(bytes: &[u8]) -> windows::core::Result<IBuffer> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    writer.DetachBuffer()
}

fn step<T>(what: &str, r: windows::core::Result<T>) -> Result<T> {
    r.map_err(|e| format!("{what}: {e} (code {:#010x})", e.code().0))
}

fn bt_error(e: BluetoothError) -> &'static str {
    match e {
        BluetoothError::Success => "Success",
        BluetoothError::RadioNotAvailable => "RadioNotAvailable",
        BluetoothError::ResourceInUse => "ResourceInUse",
        BluetoothError::DeviceNotConnected => "DeviceNotConnected",
        BluetoothError::OtherError => "OtherError",
        BluetoothError::DisabledByPolicy => "DisabledByPolicy",
        BluetoothError::NotSupported => "NotSupported",
        BluetoothError::DisabledByUser => "DisabledByUser",
        BluetoothError::ConsentRequired => "ConsentRequired",
        BluetoothError::TransportNotSupported => "TransportNotSupported",
        _ => "unknown error",
    }
}

pub fn wait_for_enter(prompt: &str) {
    println!("{prompt}");
    let _ = std::io::stdin().lock().read_line(&mut String::new());
}

pub fn run() -> Result<()> {
    println!("Omniput feasibility test: Windows as a Bluetooth LE keyboard and mouse\n");
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|e| format!("starting COM: {e}"))?;

    check_adapter()?;

    // ---- the HID service ----
    let hid = step(
        "creating the HID service",
        GattServiceProvider::CreateAsync(uuid16(HID_SERVICE)).and_then(|op| op.join()),
    )?;
    let error = step("reading the result", hid.Error())?;
    if error != BluetoothError::Success {
        return Err(format!(
            "Windows refused to publish the HID service (0x1812): {}.\n\
             This is the main question of this test: it means a plain app may not be \
             able to act as a Bluetooth keyboard on this PC.",
            bt_error(error)
        ));
    }
    println!("[ok] HID service (0x1812) created: Windows allows it.");
    let provider = step("getting the service", hid.ServiceProvider())?;
    let service = step("getting the service", provider.Service())?;

    // bcdHID 1.11, country 0, flags: normally connectable
    add(
        &service,
        HID_INFORMATION,
        Props::READ,
        Some(&[0x11, 0x01, 0x00, 0x02]),
    )?;
    add(&service, REPORT_MAP_CHAR, Props::READ, Some(REPORT_MAP))?;

    let protocol = add(
        &service,
        PROTOCOL_MODE,
        Props::READ | Props::WRITE_NO_RESPONSE,
        None,
    )?;
    answer_reads(&protocol, vec![0x01], "Protocol Mode")?; // report protocol
    accept_writes(&protocol, "Protocol Mode", |v| format!("set to {v:02x?}"))?;

    let control = add(&service, HID_CONTROL_POINT, Props::WRITE_NO_RESPONSE, None)?;
    accept_writes(&control, "HID Control Point", |v| match v.first() {
        Some(0) => "suspend".into(),
        Some(1) => "exit suspend".into(),
        _ => format!("{v:02x?}"),
    })?;

    let keyboard = add(&service, REPORT, Props::READ | Props::NOTIFY, None)?;
    reference(&keyboard, 1, 1)?; // report 1, input
    answer_reads(&keyboard, vec![0; 8], "keyboard report")?;

    let leds = add(
        &service,
        REPORT,
        Props::READ | Props::WRITE | Props::WRITE_NO_RESPONSE,
        None,
    )?;
    reference(&leds, 1, 2)?; // report 1, output
    answer_reads(&leds, vec![0], "keyboard lights")?;
    accept_writes(&leds, "keyboard lights", |v| format!("{v:02x?}"))?;

    let mouse = add(&service, REPORT, Props::READ | Props::NOTIFY, None)?;
    reference(&mouse, 2, 1)?; // report 2, input
    answer_reads(&mouse, vec![0; 4], "mouse report")?;
    println!("[ok] HID characteristics added (report map, keyboard, lights, mouse).");

    let subscribers = Arc::new(AtomicU8::new(0));
    let count = subscribers.clone();
    step(
        "watching subscriptions",
        keyboard.SubscribedClientsChanged(&TypedEventHandler::new(
            move |sender: Ref<GattLocalCharacteristic>, _| {
                if let Some(c) = sender.as_ref() {
                    let n = c.SubscribedClients()?.Size()? as u8;
                    let before = count.swap(n, Ordering::SeqCst);
                    if n > before {
                        println!(
                            "\n[ok] A computer paired and subscribed to the keyboard ({n} now).\n     \
                             Put the cursor in Notepad on it, then press Enter here to type \"a\"."
                        );
                    } else if n < before {
                        println!("\n[..] A computer unsubscribed ({n} left).");
                    }
                }
                Ok(())
            },
        )),
    )?;

    // ---- battery service (HID over GATT asks for one; optional here) ----
    let battery = battery_service();

    // ---- advertise ----
    let params = step(
        "advertising parameters",
        GattServiceProviderAdvertisingParameters::new(),
    )?;
    step("advertising", params.SetIsConnectable(true))?;
    step("advertising", params.SetIsDiscoverable(true))?;
    step(
        "watching advertising",
        provider.AdvertisementStatusChanged(&TypedEventHandler::new(
            |_, args: Ref<GattServiceProviderAdvertisementStatusChangedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let status = match a.Status()? {
                        GattServiceProviderAdvertisementStatus::Created => "created",
                        GattServiceProviderAdvertisementStatus::Stopped => "stopped",
                        GattServiceProviderAdvertisementStatus::Started => "started",
                        GattServiceProviderAdvertisementStatus::Aborted => "ABORTED",
                        GattServiceProviderAdvertisementStatus::StartedWithoutAllAdvertisementData => {
                            "started without all advertisement data"
                        }
                        _ => "unknown",
                    };
                    println!("[..] Advertising: {status} ({})", bt_error(a.Error()?));
                }
                Ok(())
            },
        )),
    )?;
    step(
        "starting to advertise",
        provider.StartAdvertisingWithParameters(&params),
    )?;
    if let Some(b) = &battery {
        let p = step(
            "battery advertising",
            GattServiceProviderAdvertisingParameters::new(),
        )?;
        step("battery advertising", p.SetIsConnectable(true))?;
        step("battery advertising", p.SetIsDiscoverable(false))?;
        if let Err(e) = b.StartAdvertisingWithParameters(&p) {
            println!("[!!] Battery service not published ({e}); continuing without it.");
        }
    }

    println!(
        "\nNow, on the OTHER computer: Settings > Bluetooth & devices > Add device > Bluetooth,\n\
         and choose this PC's name. Accept any pairing prompt on both computers.\n\
         \n\
         Commands here:  Enter = type \"a\"   m + Enter = move the pointer right   q + Enter = quit\n"
    );

    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        match line.trim() {
            "q" => break,
            "m" => {
                for _ in 0..5 {
                    notify(&mouse, &[0, 40, 0, 0], "mouse move")?;
                }
            }
            "" => {
                notify(&keyboard, &[0, 0, 0x04, 0, 0, 0, 0, 0], "press a")?;
                notify(&keyboard, &[0; 8], "release")?;
            }
            other => println!("Unknown command {other:?}. Enter, m or q."),
        }
    }
    let _ = provider.StopAdvertising();
    if let Some(b) = battery {
        let _ = b.StopAdvertising();
    }
    println!("Stopped advertising.");
    Ok(())
}

fn check_adapter() -> Result<()> {
    let adapter = BluetoothAdapter::GetDefaultAsync()
        .and_then(|op| op.join())
        .map_err(|_| {
            "No Bluetooth adapter found. Is Bluetooth turned on in Settings?".to_string()
        })?;
    let le = step("checking LE support", adapter.IsLowEnergySupported())?;
    let peripheral = step(
        "checking peripheral role",
        adapter.IsPeripheralRoleSupported(),
    )?;
    let secure = adapter
        .AreLowEnergySecureConnectionsSupported()
        .unwrap_or(false);
    println!("[..] Bluetooth Low Energy supported:      {}", yes(le));
    println!(
        "[..] LE peripheral role supported:        {}",
        yes(peripheral)
    );
    println!("[..] LE Secure Connections supported:     {}", yes(secure));
    if let Ok(radio) = adapter.GetRadioAsync().and_then(|op| op.join()) {
        let on = radio.State().map(|s| s == RadioState::On).unwrap_or(false);
        println!("[..] Bluetooth radio on:                  {}", yes(on));
        if !on {
            return Err("Bluetooth is off. Turn it on in Settings > Bluetooth & devices.".into());
        }
    }
    if !le || !peripheral {
        return Err(
            "This PC's Bluetooth adapter can't act as a Bluetooth LE device \
                    (peripheral role), so it can't be a Bluetooth keyboard. A USB Bluetooth \
                    adapter that supports the LE peripheral role would be needed."
                .into(),
        );
    }
    Ok(())
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "NO" }
}

struct Props;
impl Props {
    const READ: GattCharacteristicProperties = GattCharacteristicProperties::Read;
    const WRITE: GattCharacteristicProperties = GattCharacteristicProperties::Write;
    const WRITE_NO_RESPONSE: GattCharacteristicProperties =
        GattCharacteristicProperties::WriteWithoutResponse;
    const NOTIFY: GattCharacteristicProperties = GattCharacteristicProperties::Notify;
}

fn add(
    service: &GattLocalService,
    uuid: u16,
    props: GattCharacteristicProperties,
    value: Option<&[u8]>,
) -> Result<GattLocalCharacteristic> {
    let what = format!("adding characteristic {uuid:#06x}");
    let p = step(&what, GattLocalCharacteristicParameters::new())?;
    step(&what, p.SetCharacteristicProperties(props))?;
    step(&what, p.SetReadProtectionLevel(PROTECTION))?;
    step(&what, p.SetWriteProtectionLevel(PROTECTION))?;
    if let Some(v) = value {
        step(&what, buffer(v).and_then(|b| p.SetStaticValue(&b)))?;
    }
    let r = step(
        &what,
        service
            .CreateCharacteristicAsync(uuid16(uuid), &p)
            .and_then(|op| op.join()),
    )?;
    let error = step(&what, r.Error())?;
    if error != BluetoothError::Success {
        return Err(format!("{what}: {}", bt_error(error)));
    }
    step(&what, r.Characteristic())
}

/// Report Reference descriptor: which report ID and type this is.
fn reference(c: &GattLocalCharacteristic, id: u8, kind: u8) -> Result<()> {
    let what = "adding a Report Reference descriptor";
    let p = step(what, GattLocalDescriptorParameters::new())?;
    step(what, buffer(&[id, kind]).and_then(|b| p.SetStaticValue(&b)))?;
    step(what, p.SetReadProtectionLevel(PROTECTION))?;
    let r = step(
        what,
        c.CreateDescriptorAsync(uuid16(REPORT_REFERENCE), &p)
            .and_then(|op| op.join()),
    )?;
    let error = step(what, r.Error())?;
    if error != BluetoothError::Success {
        return Err(format!("{what}: {}", bt_error(error)));
    }
    Ok(())
}

fn answer_reads(c: &GattLocalCharacteristic, value: Vec<u8>, name: &'static str) -> Result<()> {
    step(
        "handling reads",
        c.ReadRequested(&TypedEventHandler::new(
            move |_, args: Ref<GattReadRequestedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let deferral = a.GetDeferral()?;
                    if let Ok(request) = a.GetRequestAsync().and_then(|op| op.join()) {
                        request.RespondWithValue(&buffer(&value)?)?;
                        println!("[..] The other computer read the {name}.");
                    }
                    deferral.Complete()?;
                }
                Ok(())
            },
        )),
    )
    .map(|_| ())
}

fn accept_writes(
    c: &GattLocalCharacteristic,
    name: &'static str,
    describe: impl Fn(&[u8]) -> String + Send + Sync + 'static,
) -> Result<()> {
    step(
        "handling writes",
        c.WriteRequested(&TypedEventHandler::new(
            move |_, args: Ref<GattWriteRequestedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let deferral = a.GetDeferral()?;
                    if let Ok(request) = a.GetRequestAsync().and_then(|op| op.join()) {
                        let value = request.Value()?;
                        let reader = windows::Storage::Streams::DataReader::FromBuffer(&value)?;
                        let mut bytes = vec![0u8; reader.UnconsumedBufferLength()? as usize];
                        reader.ReadBytes(&mut bytes)?;
                        println!("[..] {name}: {}", describe(&bytes));
                        if request.Option()? == GattWriteOption::WriteWithResponse {
                            request.Respond()?;
                        }
                    }
                    deferral.Complete()?;
                }
                Ok(())
            },
        )),
    )
    .map(|_| ())
}

fn battery_service() -> Option<GattServiceProvider> {
    let made = (|| -> windows::core::Result<Option<GattServiceProvider>> {
        let r = GattServiceProvider::CreateAsync(uuid16(BATTERY_SERVICE))?.join()?;
        if r.Error()? != BluetoothError::Success {
            println!("[!!] Battery service refused: {}", bt_error(r.Error()?));
            return Ok(None);
        }
        let provider = r.ServiceProvider()?;
        let p = GattLocalCharacteristicParameters::new()?;
        p.SetCharacteristicProperties(Props::READ)?;
        p.SetReadProtectionLevel(PROTECTION)?;
        p.SetStaticValue(&buffer(&[100])?)?; // 100 %
        let c = provider
            .Service()?
            .CreateCharacteristicAsync(uuid16(BATTERY_LEVEL), &p)?
            .join()?;
        if c.Error()? != BluetoothError::Success {
            println!("[!!] Battery level refused: {}", bt_error(c.Error()?));
            return Ok(None);
        }
        Ok(Some(provider))
    })();
    match made {
        Ok(Some(p)) => {
            println!("[ok] Battery service (0x180F) created.");
            Some(p)
        }
        Ok(None) => None,
        Err(e) => {
            println!("[!!] Battery service not created ({e}); continuing without it.");
            None
        }
    }
}

fn notify(c: &GattLocalCharacteristic, report: &[u8], what: &str) -> Result<()> {
    let clients = step("listing subscribers", c.SubscribedClients())?;
    if step("listing subscribers", clients.Size())? == 0 {
        println!("No computer has subscribed yet. Pair the other computer first.");
        return Ok(());
    }
    let results = step(
        what,
        buffer(report)
            .and_then(|b| c.NotifyValueAsync(&b))
            .and_then(|op| op.join()),
    )?;
    for r in results {
        let status = step(what, r.Status())?;
        let text = match status {
            GattCommunicationStatus::Success => "sent".to_string(),
            GattCommunicationStatus::Unreachable => "UNREACHABLE".to_string(),
            GattCommunicationStatus::AccessDenied => "ACCESS DENIED".to_string(),
            GattCommunicationStatus::ProtocolError => format!(
                "PROTOCOL ERROR {:?}",
                r.ProtocolError().and_then(|p| p.Value()).ok()
            ),
            _ => format!("status {}", status.0),
        };
        println!("[..] {what}: {text}");
    }
    Ok(())
}
