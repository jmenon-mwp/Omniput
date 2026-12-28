//! BlueZ over D-Bus (zbus): power the adapter, register the keyboard's SDP
//! record, and while pairing, be the agent that asks before anything pairs.
//!
//! zbus 6 is async; a connection does its work only while some thread runs
//! it. The registration connection must also stay open, because BlueZ drops
//! the profile and agent when it closes, so it lives on a thread of its own.

use std::collections::HashMap;
use std::io::BufRead;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use zbus::{Connection, DBusError, ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

use super::hidp::{HID_UUID, sdp_record};
use crate::say;

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

const PROFILE_PATH: &str = "/omniput/profile";
const AGENT_PATH: &str = "/omniput/agent";

pub struct Started {
    /// The adapter's address, as "AA:BB:...".
    pub address: String,
    /// The adapter's name, as other computers see it.
    pub alias: String,
}

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

/// Asks here, in the terminal, before anything can pair.
struct Agent;

fn ask(question: &str) -> Result<(), AgentError> {
    say!("\n{question} [y/N]");
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    if answer.trim().eq_ignore_ascii_case("y") {
        Ok(())
    } else {
        Err(AgentError::Rejected("refused".into()))
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn request_confirmation(
        &self,
        _device: ObjectPath<'_>,
        passkey: u32,
    ) -> Result<(), AgentError> {
        ask(&format!(
            "Does the other computer show the code {passkey:06}?"
        ))
    }

    fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), AgentError> {
        ask(&format!("Allow {} to pair?", address_of(device.as_str())))
    }

    fn authorize_service(&self, _device: ObjectPath<'_>, uuid: &str) -> Result<(), AgentError> {
        if uuid.eq_ignore_ascii_case(HID_UUID) {
            Ok(()) // keyboard and mouse only
        } else {
            Err(AgentError::Rejected("refused".into()))
        }
    }

    fn cancel(&self) {
        say!("Pairing was cancelled.");
    }

    fn release(&self) {}
}

/// ".../dev_AA_BB_CC_DD_EE_FF" to "AA:BB:CC:DD:EE:FF".
fn address_of(path: &str) -> String {
    path.rsplit("dev_").next().unwrap_or(path).replace('_', ":")
}

fn string(v: &OwnedVariant) -> Option<String> {
    String::try_from(v.try_clone().ok()?).ok()
}

async fn objects(conn: &Connection) -> zbus::Result<Objects> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    reply.body().deserialize()
}

/// Call BlueZ, waiting while it says it is busy.
async fn patiently<F, Fut, T>(step: &str, mut call: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = zbus::Result<T>>,
{
    let end = Instant::now() + Duration::from_secs(20);
    let mut told = false;
    loop {
        match call().await {
            Ok(v) => return Ok(v),
            Err(e) => {
                let busy = ["Busy", "InProgress", "NotReady"]
                    .iter()
                    .any(|k| e.to_string().contains(&format!("org.bluez.Error.{k}")));
                if !busy || Instant::now() > end {
                    return Err(format!(
                        "Bluetooth refused to {step}: {e}\nCheck: rfkill list bluetooth ; bluetoothctl show"
                    ));
                }
                if !told {
                    say!("Bluetooth is busy; waiting to {step}...");
                    told = true;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

async fn set_property(
    conn: &Connection,
    path: &str,
    name: &str,
    value: Variant<'_>,
) -> zbus::Result<()> {
    conn.call_method(
        Some("org.bluez"),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &("org.bluez.Adapter1", name, value),
    )
    .await
    .map(|_| ())
}

fn find_adapter(
    objects: &Objects,
    name: Option<&str>,
) -> Option<(String, HashMap<String, OwnedVariant>)> {
    let mut adapters: Vec<_> = objects
        .iter()
        .filter_map(|(p, i)| {
            i.get("org.bluez.Adapter1")
                .map(|a| (p.as_str().to_string(), a))
        })
        .filter(|(p, _)| name.is_none_or(|n| p.ends_with(&format!("/{n}"))))
        .collect();
    adapters.sort_by(|a, b| a.0.cmp(&b.0));
    adapters.into_iter().next().map(|(p, a)| {
        (
            p,
            a.iter()
                .map(|(k, v)| (k.clone(), v.try_clone().unwrap()))
                .collect(),
        )
    })
}

/// Register the keyboard and mouse with BlueZ and keep the registration
/// alive on its own thread. With `pairing`, also become the pairing agent
/// and make the adapter visible for 5 minutes.
pub fn start(adapter: Option<String>, pairing: bool) -> Result<Started, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("omniput-bluez".into())
        .spawn(move || {
            zbus::block_on(async move {
                match register(adapter.as_deref(), pairing).await {
                    Ok((conn, started)) => {
                        let _ = tx.send(Ok(started));
                        let _conn = conn; // keep the registration
                        std::future::pending::<()>().await;
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            })
        })
        .map_err(|e| e.to_string())?;
    rx.recv()
        .map_err(|_| "the Bluetooth thread stopped".to_string())?
}

async fn register(adapter: Option<&str>, pairing: bool) -> Result<(Connection, Started), String> {
    let conn = Connection::system()
        .await
        .map_err(|e| format!("Bluetooth service problem: {e}"))?;
    let all = objects(&conn)
        .await
        .map_err(|e| format!("Bluetooth service problem: {e}"))?;
    let (path, props) =
        find_adapter(&all, adapter).ok_or("No Bluetooth adapter found on this machine.")?;
    let powered = props.get("Powered").and_then(|v| bool::try_from(v).ok()) == Some(true);
    if !powered {
        patiently("turn Bluetooth on", || {
            set_property(&conn, &path, "Powered", Variant::from(true))
        })
        .await?;
    }

    let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
    let record = sdp_record();
    options.insert("ServiceRecord", Variant::from(record.as_str()));
    options.insert("Role", Variant::from("server"));
    options.insert("RequireAuthentication", Variant::from(true));
    options.insert("RequireAuthorization", Variant::from(false));
    let profile = ObjectPath::try_from(PROFILE_PATH).unwrap();
    let body = (&profile, HID_UUID, &options);
    patiently("register the keyboard", || {
        conn.call_method(
            Some("org.bluez"),
            "/org/bluez",
            Some("org.bluez.ProfileManager1"),
            "RegisterProfile",
            &body,
        )
    })
    .await?;

    if pairing {
        conn.object_server()
            .at(AGENT_PATH, Agent)
            .await
            .map_err(|e| format!("starting the pairing agent: {e}"))?;
        let agent = ObjectPath::try_from(AGENT_PATH).unwrap();
        let manager = |method: &'static str, body: &'static str| {
            let agent = agent.clone();
            let conn = conn.clone();
            async move {
                if body.is_empty() {
                    conn.call_method(
                        Some("org.bluez"),
                        "/org/bluez",
                        Some("org.bluez.AgentManager1"),
                        method,
                        &(&agent,),
                    )
                    .await
                } else {
                    conn.call_method(
                        Some("org.bluez"),
                        "/org/bluez",
                        Some("org.bluez.AgentManager1"),
                        method,
                        &(&agent, body),
                    )
                    .await
                }
            }
        };
        manager("RegisterAgent", "DisplayYesNo")
            .await
            .map_err(|e| format!("registering the pairing agent: {e}"))?;
        manager("RequestDefaultAgent", "")
            .await
            .map_err(|e| format!("registering the pairing agent: {e}"))?;
        for (name, value) in [
            ("PairableTimeout", Variant::from(300u32)),
            ("DiscoverableTimeout", Variant::from(300u32)),
            ("Pairable", Variant::from(true)),
            ("Discoverable", Variant::from(true)),
        ] {
            let v = value.try_clone().map_err(|e| e.to_string())?;
            patiently(&format!("set {name}"), || {
                set_property(&conn, &path, name, v.try_clone().expect("plain value"))
            })
            .await?;
        }
        // Best effort: show up as a keyboard/mouse rather than a computer.
        if let Some(index) = path.rsplit("hci").next() {
            let _ = std::process::Command::new("btmgmt")
                .args(["--index", index, "class", "5", "192"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }

    let address = props
        .get("Address")
        .and_then(string)
        .ok_or("The adapter has no address.")?;
    let alias = props
        .get("Alias")
        .and_then(string)
        .unwrap_or_else(|| "this computer".into());
    Ok((conn, Started { address, alias }))
}

/// The names BlueZ knows for paired devices: address to alias.
pub fn device_names() -> HashMap<String, String> {
    zbus::block_on(async {
        let Ok(conn) = Connection::system().await else {
            return HashMap::new();
        };
        let Ok(all) = objects(&conn).await else {
            return HashMap::new();
        };
        all.values()
            .filter_map(|i| i.get("org.bluez.Device1"))
            .filter_map(|d| {
                Some((
                    d.get("Address").and_then(string)?,
                    d.get("Alias").and_then(string)?,
                ))
            })
            .collect()
    })
}

/// Remove BlueZ's pairing with a device.
pub fn remove_device(address: &str, adapter: Option<&str>) -> bool {
    zbus::block_on(async {
        let Ok(conn) = Connection::system().await else {
            return false;
        };
        let Ok(all) = objects(&conn).await else {
            return false;
        };
        let Some((adapter_path, _)) = find_adapter(&all, adapter) else {
            return false;
        };
        let device = format!("{adapter_path}/dev_{}", address.replace(':', "_"));
        let Ok(device) = ObjectPath::try_from(device.as_str()) else {
            return false;
        };
        conn.call_method(
            Some("org.bluez"),
            adapter_path.as_str(),
            Some("org.bluez.Adapter1"),
            "RemoveDevice",
            &(&device,),
        )
        .await
        .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_path_to_address() {
        assert_eq!(
            address_of("/org/bluez/hci0/dev_00_11_22_33_44_55"),
            "00:11:22:33:44:55"
        );
    }
}
