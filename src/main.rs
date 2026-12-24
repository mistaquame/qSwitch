#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod profiles;
mod riot;
mod ui;

fn main() {
    let _instance = match riot::single_instance() {
        Ok(instance) => instance,
        Err(error) => {
            riot::show_error(&error.to_string());
            return;
        }
    };
    gpui_platform::application().run(ui::open);
}
