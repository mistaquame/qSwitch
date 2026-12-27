#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat;
mod deceive;
mod desktop;
mod devlog;
mod particles;
mod profiles;
mod riot;
mod ui;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let shortcut = if first.as_deref().and_then(|arg| arg.to_str()) == Some(desktop::LAUNCH_ARG) {
        let request = args
            .next()
            .zip(args.next())
            .and_then(|(product, name)| desktop::parse_shortcut(name.to_str()?, product.to_str()?));
        if request.is_none() || args.next().is_some() {
            riot::show_error("Invalid qSwitch desktop shortcut.");
            return;
        }
        request
    } else {
        None
    };
    if first.as_deref().and_then(|arg| arg.to_str()) == Some(riot::INSTALL_HOSTS_ARG) {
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
    let updated_from =
        if first.as_deref().and_then(|arg| arg.to_str()) == Some(riot::UPDATED_FROM_ARG) {
            let Some(pid) = args.next().and_then(|arg| arg.to_str()?.parse().ok()) else {
                riot::show_error("Missing qSwitch update process.");
                return;
            };
            if let Err(error) = riot::wait_for_update_parent(pid) {
                riot::show_error(&format!(
                    "Could not restart qSwitch after updating: {error}"
                ));
                return;
            }
            Some(pid)
        } else {
            None
        };
    let _instance = match riot::single_instance() {
        Ok(instance) => instance,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::AlreadyExists
                && let Some((name, product)) = shortcut.as_ref()
                && desktop::forward_shortcut(name, *product)
            {
                return;
            }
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
    gpui_platform::application().run(move |cx| ui::open(cx, updated_from, shortcut));
    log::info!("app.stop");
}
