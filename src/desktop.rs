use crate::{
    profiles::validate_name,
    riot::{self, Product},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM},
    Graphics::Gdi::{
        AddFontMemResourceEx, CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
        DEFAULT_GUI_FONT, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
        FF_DONTCARE, FillRect, GetDC, GetStockObject, GetTextExtentPoint32W, HDC, HFONT, HGDIOBJ,
        OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    },
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
    UI::{
        Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Empty,
    Account { chip: Option<u32>, index: usize },
    Product { accent: u32 },
}

struct MenuEntry {
    label: String,
    kind: Kind,
    disabled: bool,
}

fn color(rgb: u32) -> u32 {
    let (r, g, b) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    r | (g << 8) | (b << 16)
}

fn blend(fg: u32, bg: u32, alpha: f32) -> u32 {
    let mix = |shift: u32| {
        let f = ((fg >> shift) & 0xff) as f32;
        let b = ((bg >> shift) & 0xff) as f32;
        ((f * alpha + b * (1.0 - alpha)).round() as u32) << shift
    };
    mix(16) | mix(8) | mix(0)
}

#[derive(Clone, Copy)]
struct MenuTheme {
    bg: u32,
    ink: u32,
    faint: u32,
    hover_bg: u32,
    hover_ink: u32,
}

impl MenuTheme {
    fn new(dark: bool) -> Self {
        if dark {
            let bg = 0x101014;
            let ink = 0xf2f1ee;
            Self {
                bg,
                ink,
                faint: blend(ink, bg, 0.38),
                hover_bg: 0xffffff,
                hover_ink: 0x0b0b0c,
            }
        } else {
            let bg = 0xfaf9f7;
            let ink = 0x101014;
            Self {
                bg,
                ink,
                faint: blend(ink, bg, 0.42),
                hover_bg: 0x101014,
                hover_ink: 0xf2f1ee,
            }
        }
    }
}

const APP_HUES: [u32; 6] = [0x2f7bf5, 0xe8573f, 0x8b5cf6, 0xf2a516, 0xe8204f, 0x7bb51c];
const ON_HUE: u32 = 0x000000;
const LEAGUE_BLUE: u32 = 0x2ea5fa;
const TFT_YELLOW: u32 = 0xdac604;
const VALORANT_RED: u32 = 0xff4655;
const ITEM_HEIGHT: u32 = 34;
static DARK: AtomicBool = AtomicBool::new(true);

pub fn set_theme(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

pub const LAUNCH_ARG: &str = "--launch-profile";
const TRAY_MESSAGE: u32 = WM_APP + 1;
const SHORTCUT_MESSAGE: usize = 0x515357;
static SHORTCUT: Mutex<Option<LaunchRequest>> = Mutex::new(None);
static MINIMIZE_TO_TRAY: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static ACCOUNTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static TRACKED_GAME: Mutex<Option<(String, Product)>> = Mutex::new(None);

pub fn set_accounts(accounts: Vec<String>) {
    if let Ok(mut current) = ACCOUNTS.lock() {
        *current = accounts;
    }
}

pub fn set_tracked_game(game: Option<(String, Product)>) {
    if let Ok(mut current) = TRACKED_GAME.lock() {
        *current = game;
    }
}

pub fn set_minimize_to_tray(enabled: bool) {
    MINIMIZE_TO_TRAY.store(enabled, Ordering::Relaxed);
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn parse_shortcut(name: &str, product: &str) -> Option<(String, Product)> {
    Some((validate_name(name).ok()?, Product::from_key(product)?))
}

pub struct LaunchRequest {
    pub name: String,
    pub product: Product,
    pub from_tray: bool,
}

pub fn take_shortcut() -> Option<LaunchRequest> {
    SHORTCUT.lock().ok()?.take()
}

pub fn forward_shortcut(name: &str, product: Product) -> bool {
    let payload = format!("{}\n{name}", product.key());
    let data = COPYDATASTRUCT {
        dwData: SHORTCUT_MESSAGE,
        cbData: payload.len() as u32,
        lpData: payload.as_ptr().cast_mut().cast(),
    };
    let mut result = 0;
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide("qSwitch").as_ptr());
        !hwnd.is_null()
            && !GetPropW(hwnd, wide("qSwitch.Desktop").as_ptr()).is_null()
            && SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                0,
                (&data as *const COPYDATASTRUCT) as LPARAM,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                2000,
                &mut result,
            ) != 0
            && result == 1
    }
}

fn hwnd(window: &gpui::Window) -> Option<HWND> {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    Some(handle.hwnd.get() as HWND)
}

fn restore_window(hwnd: HWND) {
    unsafe {
        let command = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, command);
        SetForegroundWindow(hwnd);
    }
}

struct MenuFonts {
    mono: HFONT,
    mono_bold: HFONT,
    display: HFONT,
}

thread_local! {
    static FONTS: std::cell::RefCell<Option<MenuFonts>> = const { std::cell::RefCell::new(None) };
}

unsafe fn create_font(face: &str, height: i32, weight: u32) -> HFONT {
    let name = wide(face);
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            0,
            CLEARTYPE_QUALITY as u32,
            FF_DONTCARE as u32,
            name.as_ptr(),
        )
    }
}

fn with_fonts<R>(f: impl FnOnce(&MenuFonts) -> R) -> R {
    FONTS.with(|cell| {
        let mut fonts = cell.borrow_mut();
        if fonts.is_none() {
            unsafe {
                let count = 0u32;
                for bytes in [
                    &include_bytes!("../assets/fonts/GeistMono-Medium.ttf")[..],
                    &include_bytes!("../assets/fonts/GeistMono-SemiBold.ttf")[..],
                    &include_bytes!("../assets/fonts/Archivo-SemiBold.ttf")[..],
                ] {
                    AddFontMemResourceEx(
                        bytes.as_ptr().cast(),
                        bytes.len() as u32,
                        std::ptr::null(),
                        &count,
                    );
                }

                *fonts = Some(MenuFonts {
                    mono: create_font("Geist Mono", 12, 500),
                    mono_bold: create_font("Geist Mono SemiBold", 12, 600),
                    display: create_font("Archivo SemiBold", 15, 600),
                });
            }
        }
        let fonts = fonts.as_ref().expect("menu fonts initialised");
        f(fonts)
    })
}

fn text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE { cx: 0, cy: 0 };
    unsafe {
        let old = if !font.is_null() {
            SelectObject(hdc, font as HGDIOBJ)
        } else {
            std::ptr::null_mut()
        };
        GetTextExtentPoint32W(hdc, utf16.as_ptr(), utf16.len() as i32, &mut size);
        if !old.is_null() {
            SelectObject(hdc, old);
        }
    }
    size.cx
}

fn measure_entry(entry: &MenuEntry) -> u32 {
    let dc = unsafe { GetDC(std::ptr::null_mut()) };
    if dc.is_null() {
        return 200;
    }
    let width = with_fonts(|fonts| match entry.kind {
        Kind::Empty => text_width(dc, fonts.mono, &entry.label.to_uppercase()) + 28,
        Kind::Account { .. } => text_width(dc, fonts.display, &entry.label) + 48 + 40,
        Kind::Product { .. } => {
            text_width(dc, fonts.mono_bold, &entry.label.to_uppercase()) + 34 + 20
        }
    });
    unsafe { ReleaseDC(std::ptr::null_mut(), dc) };
    width.max(180) as u32
}

unsafe fn append_owner_item(
    menu: HMENU,
    entry: MenuEntry,
    id: usize,
    submenu: HMENU,
) -> *mut MenuEntry {
    let disabled = entry.disabled;
    let entry = Box::into_raw(Box::new(entry));
    let mut info: MENUITEMINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MENUITEMINFOW>() as u32;
    info.fMask = MIIM_FTYPE | MIIM_ID | MIIM_DATA;
    info.fType = MFT_OWNERDRAW;
    if disabled {
        info.fMask |= MIIM_STATE;
        info.fState = MFS_DISABLED;
    }
    info.wID = id as u32;
    info.dwItemData = entry as usize;
    if !submenu.is_null() {
        info.fMask |= MIIM_SUBMENU;
        info.hSubMenu = submenu;
    }
    let count = unsafe { GetMenuItemCount(menu) };
    unsafe {
        InsertMenuItemW(menu, count as u32, 1, &info);
    }
    entry
}

pub fn same_launch(current: &(String, Product), name: &str, product: Product) -> bool {
    current.1 == product && current.0.eq_ignore_ascii_case(name)
}

fn show_context_menu(hwnd: HWND) {
    let accounts = ACCOUNTS
        .lock()
        .map(|accounts| accounts.clone())
        .unwrap_or_default();
    let running = TRACKED_GAME
        .lock()
        .map(|running| running.clone())
        .unwrap_or_default()
        .filter(|(_, product)| riot::game_process_running(*product));
    let theme = MenuTheme::new(DARK.load(Ordering::Relaxed));
    let mut commands = Vec::new();
    let mut entries: Vec<*mut MenuEntry> = Vec::new();
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let back = CreateSolidBrush(color(theme.bg));
        let mut info: MENUINFO = std::mem::zeroed();
        info.cbSize = size_of::<MENUINFO>() as u32;
        info.fMask = MIM_BACKGROUND;
        info.hbrBack = back;
        SetMenuInfo(menu, &info);
        if accounts.is_empty() {
            entries.push(append_owner_item(
                menu,
                MenuEntry {
                    label: "No saved accounts".into(),
                    kind: Kind::Empty,
                    disabled: true,
                },
                0,
                std::ptr::null_mut(),
            ));
        }
        for (index, name) in accounts.iter().enumerate() {
            let submenu = CreatePopupMenu();
            if submenu.is_null() {
                continue;
            }
            SetMenuInfo(submenu, &info);
            for product in [Product::League, Product::Tft, Product::Valorant] {
                let disabled = running
                    .as_ref()
                    .is_some_and(|current| same_launch(current, name, product));
                let command = commands.len() + 1;
                commands.push((name.clone(), product));
                let accent = match product {
                    Product::League => LEAGUE_BLUE,
                    Product::Tft => TFT_YELLOW,
                    Product::Valorant => VALORANT_RED,
                };
                entries.push(append_owner_item(
                    submenu,
                    MenuEntry {
                        label: product.label().into(),
                        kind: Kind::Product { accent },
                        disabled,
                    },
                    command,
                    std::ptr::null_mut(),
                ));
            }
            entries.push(append_owner_item(
                menu,
                MenuEntry {
                    label: name.clone(),
                    kind: Kind::Account {
                        chip: Some(APP_HUES[index % APP_HUES.len()]),
                        index: index + 1,
                    },
                    disabled: false,
                },
                0,
                submenu,
            ));
        }
        let mut point = std::mem::zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        DeleteObject(back as HGDIOBJ);
        for entry in entries {
            drop(Box::from_raw(entry));
        }
        if let Some((name, product)) = commands.get(selected.wrapping_sub(1)) {
            if let Ok(mut pending) = SHORTCUT.try_lock()
                && pending.is_none()
            {
                *pending = Some(LaunchRequest {
                    name: name.clone(),
                    product: *product,
                    from_tray: true,
                });
            }
            restore_window(hwnd);
        }
    }
}

unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    text: &str,
    rect: &mut RECT,
    flags: u32,
    foreground: u32,
) {
    unsafe {
        let old = if !font.is_null() {
            SelectObject(hdc, font as HGDIOBJ)
        } else {
            SelectObject(hdc, GetStockObject(DEFAULT_GUI_FONT))
        };
        SetTextColor(hdc, color(foreground));
        let label: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(hdc, label.as_ptr(), label.len() as i32, rect, flags);
        if !old.is_null() {
            SelectObject(hdc, old);
        }
    }
}

unsafe fn draw_menu_item(draw: &DRAWITEMSTRUCT) {
    let Some(entry) = (unsafe { (draw.itemData as *const MenuEntry).as_ref() }) else {
        return;
    };
    let theme = MenuTheme::new(DARK.load(Ordering::Relaxed));
    let selected = draw.itemState & ODS_SELECTED != 0 && !entry.disabled;
    let bg = if selected { theme.hover_bg } else { theme.bg };
    let fg = if selected { theme.hover_ink } else { theme.ink };
    let faint = if selected {
        theme.hover_ink
    } else {
        theme.faint
    };
    let brush = unsafe { CreateSolidBrush(color(bg)) };
    unsafe {
        FillRect(draw.hDC, &draw.rcItem, brush);
        DeleteObject(brush as HGDIOBJ);
        SetBkMode(draw.hDC, TRANSPARENT as i32);
    }
    with_fonts(|fonts| match entry.kind {
        Kind::Empty => unsafe {
            let mut rect = draw.rcItem;
            rect.left += 14;
            draw_text(
                draw.hDC,
                fonts.mono,
                &entry.label.to_uppercase(),
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT,
                faint,
            );
        },
        Kind::Account { chip, index } => unsafe {
            let mut rect = draw.rcItem;
            if let Some(hue) = chip {
                let size = 24;
                let top = rect.top + (rect.bottom - rect.top - size) / 2;
                let chip_rect = RECT {
                    left: rect.left + 12,
                    top,
                    right: rect.left + 12 + size,
                    bottom: top + size,
                };
                let chip_brush = CreateSolidBrush(color(hue));
                FillRect(draw.hDC, &chip_rect, chip_brush);
                DeleteObject(chip_brush as HGDIOBJ);
                let mut number = chip_rect;
                draw_text(
                    draw.hDC,
                    fonts.mono_bold,
                    &format!("{index:02}"),
                    &mut number,
                    DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                    ON_HUE,
                );
            }
            rect.left += 48;
            rect.right -= 24;
            draw_text(
                draw.hDC,
                fonts.display,
                &entry.label,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT,
                fg,
            );
        },
        Kind::Product { accent } => unsafe {
            let mut rect = draw.rcItem;
            let top = rect.top + (rect.bottom - rect.top - 8) / 2;
            let swatch = RECT {
                left: rect.left + 16,
                top,
                right: rect.left + 24,
                bottom: top + 8,
            };
            let swatch_brush = CreateSolidBrush(color(if entry.disabled {
                blend(accent, bg, 0.32)
            } else {
                accent
            }));
            FillRect(draw.hDC, &swatch, swatch_brush);
            DeleteObject(swatch_brush as HGDIOBJ);
            rect.left += 34;
            draw_text(
                draw.hDC,
                fonts.mono_bold,
                &entry.label.to_uppercase(),
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT,
                if entry.disabled { faint } else { fg },
            );
        },
    });
}

pub fn hide_to_tray() {
    let handle = WINDOW.load(Ordering::Relaxed);
    if handle != 0 && ensure_tray_icon(handle as HWND) {
        unsafe {
            ShowWindow(handle as HWND, SW_HIDE);
        }
    }
}

pub fn attach(window: &gpui::Window) {
    let Some(hwnd) = hwnd(window) else { return };
    WINDOW.store(hwnd as isize, Ordering::Relaxed);
    unsafe {
        let taskbar = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        if SetWindowSubclass(hwnd, Some(window_message), 1, taskbar as usize) != 0 {
            SetPropW(
                hwnd,
                wide("qSwitch.Desktop").as_ptr(),
                std::ptr::dangling_mut(),
            );
            ensure_tray_icon(hwnd);
        }
    }
}

fn ensure_tray_icon(hwnd: HWND) -> bool {
    tray_icon(hwnd, NIM_MODIFY) || tray_icon(hwnd, NIM_ADD)
}

fn tray_icon(hwnd: HWND, message: u32) -> bool {
    let mut icon = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_MESSAGE,
        #[allow(clippy::manual_dangling_ptr)]
        hIcon: unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16) },
        ..Default::default()
    };
    let tip = wide("qSwitch — click to restore");
    icon.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe { Shell_NotifyIconW(message, &icon) != 0 }
}

unsafe extern "system" fn window_message(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    taskbar: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_SYSCOMMAND
                if wp & 0xFFF0 == SC_MINIMIZE as usize
                    && MINIMIZE_TO_TRAY.load(Ordering::Relaxed) =>
            {
                if ensure_tray_icon(hwnd) {
                    ShowWindow(hwnd, SW_HIDE);
                    return 0;
                }
            }
            TRAY_MESSAGE if matches!(lp as u32, WM_LBUTTONUP | NIN_SELECT) => {
                restore_window(hwnd);
                return 0;
            }
            TRAY_MESSAGE if lp as u32 == WM_RBUTTONUP => {
                show_context_menu(hwnd);
                return 0;
            }
            WM_MEASUREITEM => {
                let measure = &mut *(lp as *mut MEASUREITEMSTRUCT);
                if measure.CtlType == ODT_MENU {
                    let entry = (measure.itemData as *const MenuEntry).as_ref();
                    measure.itemHeight = ITEM_HEIGHT;
                    measure.itemWidth = entry.map(measure_entry).unwrap_or(200);
                    return 1;
                }
            }
            WM_DRAWITEM => {
                let draw = &*(lp as *const DRAWITEMSTRUCT);
                if draw.CtlType == ODT_MENU {
                    draw_menu_item(draw);
                    return 1;
                }
            }
            WM_COPYDATA if lp != 0 => {
                let data = &*(lp as *const COPYDATASTRUCT);
                if data.dwData == SHORTCUT_MESSAGE
                    && (1..=512).contains(&data.cbData)
                    && !data.lpData.is_null()
                {
                    let bytes =
                        std::slice::from_raw_parts(data.lpData.cast(), data.cbData as usize);
                    if let Some(request) = std::str::from_utf8(bytes)
                        .ok()
                        .and_then(|text| text.split_once('\n'))
                        .and_then(|(product, name)| parse_shortcut(name, product))
                        && let Ok(mut pending) = SHORTCUT.try_lock()
                        && pending.is_none()
                    {
                        let (name, product) = request;
                        *pending = Some(LaunchRequest {
                            name,
                            product,
                            from_tray: false,
                        });
                        return 1;
                    }
                }
                return 0;
            }
            WM_NCDESTROY => {
                tray_icon(hwnd, NIM_DELETE);
                RemovePropW(hwnd, wide("qSwitch.Desktop").as_ptr());
                RemoveWindowSubclass(hwnd, Some(window_message), id);
            }
            msg if msg as usize == taskbar
                && taskbar != 0
                && !ensure_tray_icon(hwnd)
                && IsWindowVisible(hwnd) == 0 =>
            {
                ShowWindow(hwnd, SW_SHOW);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

pub fn minimize(window: &gpui::Window) {
    if MINIMIZE_TO_TRAY.load(Ordering::Relaxed)
        && let Some(hwnd) = hwnd(window)
    {
        unsafe {
            SendMessageW(hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        }
    } else {
        window.minimize_window();
    }
}

pub fn restore(window: &gpui::Window) {
    if let Some(hwnd) = hwnd(window) {
        unsafe {
            ShowWindow(
                hwnd,
                if IsIconic(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
        }
    }
    window.activate_window();
}

pub fn create_shortcut(name: &str, product: Product) -> io::Result<PathBuf> {
    use windows::{
        Win32::{
            System::Com::*,
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{Interface, PCWSTR},
    };
    let name = validate_name(name)?;
    let exe = std::env::current_exe()?;
    let desktop = riot::known_folder(&FOLDERID_Desktop)?;
    let path = desktop.join(format!("qSwitch - {} - {name}.lnk", product.label()));
    let target: Vec<_> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let link_path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let args = wide(&format!("{LAUNCH_ARG} {} \"{name}\"", product.key()));
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }.map_err(io::Error::other)?;
    let result = (|| {
        let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
            .map_err(io::Error::other)?;
        unsafe {
            link.SetPath(PCWSTR(target.as_ptr()))
                .map_err(io::Error::other)?;
            link.SetArguments(PCWSTR(args.as_ptr()))
                .map_err(io::Error::other)?;
            link.SetIconLocation(PCWSTR(target.as_ptr()), 0)
                .map_err(io::Error::other)?;
        }
        let persist: IPersistFile = link.cast().map_err(io::Error::other)?;
        drop(std::fs::File::create_new(&path)?);
        if let Err(error) = unsafe { persist.Save(PCWSTR(link_path.as_ptr()), true) } {
            let _ = std::fs::remove_file(&path);
            return Err(io::Error::other(error));
        }
        Ok(path)
    })();
    unsafe { CoUninitialize() };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_running_product_for_the_same_account_matches() {
        let running = ("Main".into(), Product::League);
        assert!(same_launch(&running, "main", Product::League));
        assert!(!same_launch(&running, "Main", Product::Tft));
        assert!(!same_launch(&running, "Other", Product::League));
    }

    #[test]
    fn shortcut_arguments_require_valid_names_and_products() {
        assert_eq!(
            parse_shortcut("Main", "league"),
            Some(("Main".into(), Product::League))
        );
        assert!(parse_shortcut("..", "tft").is_none());
        assert!(parse_shortcut("Main", "unknown").is_none());
    }
}
