//! macOS: not supported yet as the computer that shares its keyboard. A Mac
//! works as a target (another computer can type on it) with no software.

use crate::cli::Command;

pub const NAME: &str = "macOS";

pub fn attach_console() {}

pub fn run(_command: Command) -> Result<(), String> {
    Err(format!(
        "sharing this computer's keyboard isn't supported on {NAME} yet. \
         A Mac can still be a target: pair it with a Windows or Linux computer running Omniput."
    ))
}
