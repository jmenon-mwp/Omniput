//! The Bluetooth LE keyboard and mouse (HID over GATT), the same layout as
//! spikes/windows-ble-hid. Implements the core's `HidTransport`.
//!
//! A peripheral can't call a computer: paired computers connect to it when
//! it advertises, and subscribe to the keyboard report. A computer counts as
//! connected while it is subscribed. Every characteristic requires an
//! encrypted (paired) link, and reports only ever go to the paired
//! computer of the active slot.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use omniput_core::platform::HidTransport;
use omniput_core::report::{REPORT_MAP, Report};
use windows::Devices::Bluetooth::GenericAttributeProfile::*;
use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothError, BluetoothLEDevice};
use windows::Devices::Radios::RadioState;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataWriter, IBuffer};
use windows::core::{GUID, HSTRING, Ref};

use super::{AppEvent, Waker, describe, now};
use crate::say;

/// How long to wait for a paired computer to connect after a hotkey.
const CONNECT_TIMEOUT_MS: u64 = 6000;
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

const READ: GattCharacteristicProperties = GattCharacteristicProperties::Read;
const WRITE: GattCharacteristicProperties = GattCharacteristicProperties::Write;
const WRITE_NO_RESPONSE: GattCharacteristicProperties =
    GattCharacteristicProperties::WriteWithoutResponse;
const NOTIFY: GattCharacteristicProperties = GattCharacteristicProperties::Notify;

#[derive(Debug)]
pub struct BleError(String);
impl fmt::Display for BleError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for BleError {}

type Clients = HashMap<String, GattSubscribedClient>;

pub struct Ble {
    hid: GattServiceProvider,
    battery: Option<GattServiceProvider>,
    keyboard: GattLocalCharacteristic,
    mouse: GattLocalCharacteristic,
    keyboard_clients: Arc<Mutex<Clients>>,
    mouse_clients: Arc<Mutex<Clients>>,
    /// Device id of each paired computer, in slot order.
    ids: Vec<String>,
    /// Computers asked to connect, with deadlines.
    waiting: Vec<(String, u64)>,
    waker: Waker,
    discoverable: Option<bool>,
}

fn uuid16(short: u16) -> GUID {
    GUID::from_u128(0x0000_0000_0000_1000_8000_0080_5F9B_34FB | ((short as u128) << 96))
}

fn buffer(bytes: &[u8]) -> windows::core::Result<IBuffer> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    writer.DetachBuffer()
}

fn bt_error(e: BluetoothError) -> &'static str {
    match e {
        BluetoothError::Success => "success",
        BluetoothError::RadioNotAvailable => "the radio is not available",
        BluetoothError::ResourceInUse => "in use by another app",
        BluetoothError::DeviceNotConnected => "not connected",
        BluetoothError::DisabledByPolicy => "disabled by policy",
        BluetoothError::NotSupported => "not supported",
        BluetoothError::DisabledByUser => "disabled by the user",
        BluetoothError::ConsentRequired => "consent required",
        BluetoothError::TransportNotSupported => "transport not supported",
        _ => "other error",
    }
}

fn step<T>(what: &str, r: windows::core::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{what}: {}", describe(&e)))
}

/// Startup check: an adapter with LE and the peripheral role, switched on.
pub fn check_adapter() -> Result<(), String> {
    let adapter = BluetoothAdapter::GetDefaultAsync()
        .and_then(|op| op.join())
        .map_err(|_| "No Bluetooth adapter found. Is Bluetooth turned on in Settings?")?;
    if let Ok(radio) = adapter.GetRadioAsync().and_then(|op| op.join())
        && radio.State().ok() != Some(RadioState::On)
    {
        return Err("Bluetooth is off. Turn it on in Settings > Bluetooth & devices.".into());
    }
    let le = adapter.IsLowEnergySupported().unwrap_or(false);
    let peripheral = adapter.IsPeripheralRoleSupported().unwrap_or(false);
    if !le || !peripheral {
        return Err(
            "This PC's Bluetooth adapter can't act as a Bluetooth LE device (the \
                    \"peripheral role\"), so it can't be a Bluetooth keyboard. A USB \
                    Bluetooth adapter that supports the LE peripheral role is needed."
                .into(),
        );
    }
    Ok(())
}

impl Ble {
    pub fn start(waker: Waker) -> Result<Ble, String> {
        // The battery service first: starting it after the HID service
        // aborted and restarted the HID advertisement in testing.
        let battery = battery_service();

        let made = step(
            "creating the HID service",
            GattServiceProvider::CreateAsync(uuid16(HID_SERVICE)).and_then(|op| op.join()),
        )?;
        let error = step("creating the HID service", made.Error())?;
        if error != BluetoothError::Success {
            return Err(format!(
                "Windows refused the Bluetooth keyboard service: {}.",
                bt_error(error)
            ));
        }
        let hid = step("creating the HID service", made.ServiceProvider())?;
        let service = step("creating the HID service", hid.Service())?;

        // bcdHID 1.11, country 0, flags: normally connectable
        add(
            &service,
            HID_INFORMATION,
            READ,
            Some(&[0x11, 0x01, 0x00, 0x02]),
        )?;
        add(&service, REPORT_MAP_CHAR, READ, Some(REPORT_MAP))?;
        let protocol = add(&service, PROTOCOL_MODE, READ | WRITE_NO_RESPONSE, None)?;
        answer_reads(&protocol, vec![0x01])?; // report protocol
        accept_writes(&protocol)?;
        let control = add(&service, HID_CONTROL_POINT, WRITE_NO_RESPONSE, None)?;
        accept_writes(&control)?;

        let keyboard = add(&service, REPORT, READ | NOTIFY, None)?;
        reference(&keyboard, 1, 1)?;
        answer_reads(&keyboard, vec![0; 8])?;
        let leds = add(&service, REPORT, READ | WRITE | WRITE_NO_RESPONSE, None)?;
        reference(&leds, 1, 2)?;
        answer_reads(&leds, vec![0])?;
        accept_writes(&leds)?;
        let mouse = add(&service, REPORT, READ | NOTIFY, None)?;
        reference(&mouse, 2, 1)?;
        answer_reads(&mouse, vec![0; 4])?;

        let keyboard_clients = Arc::new(Mutex::new(Clients::new()));
        let mouse_clients = Arc::new(Mutex::new(Clients::new()));
        watch(&keyboard, keyboard_clients.clone(), Some(waker.clone()))?;
        watch(&mouse, mouse_clients.clone(), None)?;

        let w = waker.clone();
        step(
            "watching advertising",
            hid.AdvertisementStatusChanged(&TypedEventHandler::new(
                move |_, args: Ref<GattServiceProviderAdvertisementStatusChangedEventArgs>| {
                    if let Some(a) = args.as_ref() {
                        let status = match a.Status()? {
                            GattServiceProviderAdvertisementStatus::Started => "started",
                            GattServiceProviderAdvertisementStatus::Stopped => "stopped",
                            GattServiceProviderAdvertisementStatus::Aborted => "aborted",
                            GattServiceProviderAdvertisementStatus::StartedWithoutAllAdvertisementData => {
                                "started without all advertisement data"
                            }
                            _ => return Ok(()),
                        };
                        let error = a.Error()?;
                        let text = if error == BluetoothError::Success {
                            status.to_string()
                        } else {
                            format!("{status} ({})", bt_error(error))
                        };
                        w.send(AppEvent::Advertising(text));
                    }
                    Ok(())
                },
            )),
        )?;

        Ok(Ble {
            hid,
            battery,
            keyboard,
            mouse,
            keyboard_clients,
            mouse_clients,
            ids: Vec::new(),
            waiting: Vec::new(),
            waker,
            discoverable: None,
        })
    }

    /// The paired computers' device ids, in slot order.
    pub fn set_ids(&mut self, ids: Vec<String>) {
        self.ids = ids;
    }

    /// Connectable always; discoverable (shown to computers adding a
    /// device) only while pairing.
    pub fn advertise(&mut self, discoverable: bool) -> Result<(), String> {
        if self.discoverable == Some(discoverable) {
            return Ok(());
        }
        if self.discoverable.is_some() {
            let _ = self.hid.StopAdvertising();
        }
        let params = step(
            "advertising",
            GattServiceProviderAdvertisingParameters::new(),
        )?;
        step("advertising", params.SetIsConnectable(true))?;
        step("advertising", params.SetIsDiscoverable(discoverable))?;
        step(
            "advertising",
            self.hid.StartAdvertisingWithParameters(&params),
        )?;
        self.discoverable = Some(discoverable);
        Ok(())
    }

    pub fn stop(&mut self) {
        let _ = self.hid.StopAdvertising();
        if let Some(b) = &self.battery {
            let _ = b.StopAdvertising();
        }
        self.discoverable = None;
    }

    pub fn is_subscribed(&self, id: &str) -> bool {
        self.keyboard_clients.lock().unwrap().contains_key(id)
    }

    /// Devices subscribed right now (paired or not).
    pub fn subscribed(&self) -> Vec<String> {
        self.keyboard_clients
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    /// A computer came up; it is no longer waited for.
    pub fn connected(&mut self, id: &str) {
        self.waiting.retain(|(w, _)| w != id);
    }

    /// Slots whose connection deadline passed.
    pub fn timed_out(&mut self, now: u64) -> Vec<u8> {
        let (late, keep): (Vec<_>, Vec<_>) = self
            .waiting
            .drain(..)
            .partition(|(_, deadline)| *deadline <= now);
        self.waiting = keep;
        late.iter().filter_map(|(id, _)| self.slot(id)).collect()
    }

    /// The earliest connection deadline, for the main loop's timer.
    pub fn next_deadline(&self) -> Option<u64> {
        self.waiting.iter().map(|w| w.1).min()
    }

    pub fn slot(&self, id: &str) -> Option<u8> {
        self.ids.iter().position(|i| i == id).map(|i| i as u8 + 1)
    }

    fn id(&self, slot: u8) -> Result<&String, BleError> {
        self.ids
            .get((slot as usize).wrapping_sub(1))
            .ok_or_else(|| BleError(format!("no computer on slot {slot}")))
    }
}

impl HidTransport for Ble {
    type Error = BleError;

    fn connect(&mut self, slot: u8) -> Result<(), BleError> {
        let id = self.id(slot)?.clone();
        if self.is_subscribed(&id) {
            self.waker.send(AppEvent::Subscribed { id });
        } else {
            self.waiting.retain(|(w, _)| *w != id);
            self.waiting.push((id, now() + CONNECT_TIMEOUT_MS));
        }
        Ok(())
    }

    fn send(&mut self, slot: u8, report: &Report) -> Result<(), BleError> {
        let id = self.id(slot)?.clone();
        let (characteristic, clients) = match report {
            Report::Keyboard(_) => (&self.keyboard, &self.keyboard_clients),
            Report::Mouse(_) => (&self.mouse, &self.mouse_clients),
        };
        let Some(client) = clients.lock().unwrap().get(&id).cloned() else {
            return match report {
                Report::Keyboard(_) => Err(BleError("not connected".into())),
                Report::Mouse(_) => Ok(()), // keyboard-only computer
            };
        };
        let op = buffer(report.body())
            .and_then(|b| characteristic.NotifyValueForSubscribedClientAsync(&b, &client))
            .map_err(|e| BleError(describe(&e)))?;
        let waker = self.waker.clone();
        op.when(move |result| {
            let delivered = result
                .and_then(|r| r.Status())
                .is_ok_and(|s| s == GattCommunicationStatus::Success);
            if !delivered {
                waker.send(AppEvent::SendFailed { id });
            }
        })
        .map_err(|e| BleError(describe(&e)))
    }
}

fn client_id(client: &GattSubscribedClient) -> windows::core::Result<String> {
    Ok(client.Session()?.DeviceId()?.Id()?.to_string_lossy())
}

/// Keep `clients` equal to the characteristic's subscribers; tell the main
/// loop about keyboard subscriptions coming and going.
fn watch(
    c: &GattLocalCharacteristic,
    clients: Arc<Mutex<Clients>>,
    waker: Option<Waker>,
) -> Result<(), String> {
    step(
        "watching subscriptions",
        c.SubscribedClientsChanged(&TypedEventHandler::new(
            move |sender: Ref<GattLocalCharacteristic>, _| {
                let Some(c) = sender.as_ref() else {
                    return Ok(());
                };
                let mut now = Clients::new();
                for client in c.SubscribedClients()? {
                    if let Ok(id) = client_id(&client) {
                        now.insert(id, client);
                    }
                }
                let mut known = clients.lock().unwrap();
                if let Some(w) = &waker {
                    for id in now.keys().filter(|id| !known.contains_key(*id)) {
                        w.send(AppEvent::Subscribed { id: id.clone() });
                    }
                    for id in known.keys().filter(|id| !now.contains_key(*id)) {
                        w.send(AppEvent::Unsubscribed { id: id.clone() });
                    }
                }
                *known = now;
                Ok(())
            },
        )),
    )
    .map(|_| ())
}

fn add(
    service: &GattLocalService,
    uuid: u16,
    props: GattCharacteristicProperties,
    value: Option<&[u8]>,
) -> Result<GattLocalCharacteristic, String> {
    let what = format!("adding Bluetooth characteristic {uuid:#06x}");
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

/// Report Reference descriptor: which report ID and type (1 input, 2 output).
fn reference(c: &GattLocalCharacteristic, id: u8, kind: u8) -> Result<(), String> {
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

fn answer_reads(c: &GattLocalCharacteristic, value: Vec<u8>) -> Result<(), String> {
    step(
        "handling reads",
        c.ReadRequested(&TypedEventHandler::new(
            move |_, args: Ref<GattReadRequestedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let deferral = a.GetDeferral()?;
                    if let Ok(request) = a.GetRequestAsync().and_then(|op| op.join()) {
                        request.RespondWithValue(&buffer(&value)?)?;
                    }
                    deferral.Complete()?;
                }
                Ok(())
            },
        )),
    )
    .map(|_| ())
}

/// Protocol Mode, HID Control Point and the keyboard lights: accepted and
/// otherwise ignored.
fn accept_writes(c: &GattLocalCharacteristic) -> Result<(), String> {
    step(
        "handling writes",
        c.WriteRequested(&TypedEventHandler::new(
            |_, args: Ref<GattWriteRequestedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let deferral = a.GetDeferral()?;
                    if let Ok(request) = a.GetRequestAsync().and_then(|op| op.join())
                        && request.Option()? == GattWriteOption::WriteWithResponse
                    {
                        request.Respond()?;
                    }
                    deferral.Complete()?;
                }
                Ok(())
            },
        )),
    )
    .map(|_| ())
}

/// HID over GATT asks for a battery service; optional in practice.
fn battery_service() -> Option<GattServiceProvider> {
    let made = (|| -> windows::core::Result<Option<GattServiceProvider>> {
        let r = GattServiceProvider::CreateAsync(uuid16(BATTERY_SERVICE))?.join()?;
        if r.Error()? != BluetoothError::Success {
            return Ok(None);
        }
        let provider = r.ServiceProvider()?;
        let p = GattLocalCharacteristicParameters::new()?;
        p.SetCharacteristicProperties(READ)?;
        p.SetReadProtectionLevel(PROTECTION)?;
        p.SetStaticValue(&buffer(&[100])?)?;
        let c = provider
            .Service()?
            .CreateCharacteristicAsync(uuid16(BATTERY_LEVEL), &p)?
            .join()?;
        if c.Error()? != BluetoothError::Success {
            return Ok(None);
        }
        let params = GattServiceProviderAdvertisingParameters::new()?;
        params.SetIsConnectable(true)?;
        params.SetIsDiscoverable(false)?;
        provider.StartAdvertisingWithParameters(&params)?;
        Ok(Some(provider))
    })();
    match made {
        Ok(Some(p)) => Some(p),
        Ok(None) => {
            say!("Note: Windows refused the battery service; continuing without it.");
            None
        }
        Err(e) => {
            say!(
                "Note: no battery service ({}); continuing without it.",
                describe(&e)
            );
            None
        }
    }
}

/// The name Windows shows for a paired computer.
pub fn name_of(id: &str) -> String {
    BluetoothLEDevice::FromIdAsync(&HSTRING::from(id))
        .and_then(|op| op.join())
        .and_then(|d| d.Name())
        .map(|n| n.to_string_lossy())
        .ok()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Computer".to_string())
}

/// Best effort: remove Windows' own pairing too.
pub fn unpair(id: &str) {
    let done = BluetoothLEDevice::FromIdAsync(&HSTRING::from(id))
        .and_then(|op| op.join())
        .and_then(|d| d.DeviceInformation())
        .and_then(|i| i.Pairing())
        .and_then(|p| p.UnpairAsync())
        .and_then(|op| op.join());
    if done.is_err() {
        say!(
            "(Windows' own pairing could not be removed; remove it in Settings > Bluetooth & devices.)"
        );
    }
}
