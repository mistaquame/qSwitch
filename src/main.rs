#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat;
mod deceive;
mod devlog;
mod particles;
mod profiles;
mod riot;
mod ui;

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg.to_str() == Some(riot::INSTALL_HOSTS_ARG))
    {
        let code = match riot::install_localhost_hosts_entry() {
            Ok(()) => 0,
            Err(error) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "qSwitch hosts helper failed: {error}");
                1
            }
        };
        std::process::exit(code);
    }
    let _instance = match riot::single_instance() {
        Ok(instance) => instance,
        Err(error) => {
            riot::show_error(&error.to_string());
            return;
        }
    };
    #[cfg(debug_assertions)]
    if let Err(error) = riot::debug_log_directory().and_then(|path| devlog::init(&path)) {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "qSwitch debug file logging unavailable: {error}"
        );
    }
    log::info!(
        "app.start version={} pid={} build=debug",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    gpui_platform::application().run(ui::open);
    log::info!("app.stop");
}
