#![cfg_attr(not(test), windows_subsystem = "windows")]
mod api;
mod deploy;
#[cfg(not(test))]
mod desktop;
mod manager;
mod storage;
#[cfg(test)]
mod tests;
mod windows;

#[cfg(not(test))]
fn main() {
    if let Err(e) = desktop::start() {
        rfd::MessageDialog::new()
            .set_title("BRMM")
            .set_description(format!("{e:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
