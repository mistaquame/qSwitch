// Text editing adapted from GPUI 0.3.0 examples/input.rs (Apache-2.0).
use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{
    Animation, AnimationExt, App, Bounds, BoxShadow, ClipboardItem, Context, CursorStyle,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable,
    GlobalElementId, KeyBinding, LayoutId, LineCap, LineJoin, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, PathStyle, Pixels, Point, RenderImage, ShapedLine,
    SharedString, StrokeOptions, Style, StyledImage, TextRun, UTF16Selection, UnderlineStyle,
    Window, WindowBounds, WindowOptions, actions, div, fill, point, prelude::*, px, relative, rgb,
    size,
};
use unicode_segmentation::*;

actions!(navigation, [NextControl, PreviousControl, CancelDialog]);

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
    ]
);

struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    theme: Option<Theme>,
}

impl TextInput {
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.request_virtual_keyboard();

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace("\n", " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        line.closest_index_for_x(position.x - bounds.left())
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;

        if last_layout.text != self.content {
            return None;
        }
        let utf8_index = last_layout.closest_index_for_x(line_point.x);
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), style.color.opacity(0.5))
        } else {
            (content, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref() {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_pos = line.x_for_index(cursor);
        let t = input.theme.unwrap_or_else(|| Theme::from_window(window));
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_pos, bounds.top()),
                        size(px(2.), bounds.bottom() - bounds.top()),
                    ),
                    rgb(t.accent_ink),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    rgb(t.accent).opacity(0.35),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection)
        }
        let line = prepaint.line.take().unwrap();
        line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .unwrap();

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.unwrap_or_else(|| Theme::from_window(_window));
        div()
            .id("profile-name")
            .role(gpui::Role::TextInput)
            .aria_label("Profile note")
            .aria_value(self.content.clone())
            .aria_placeholder(self.placeholder.clone())
            .on_a11y_action(gpui::AccessibleAction::SetValue, {
                let entity = cx.weak_entity();
                move |data, window, cx| {
                    if let Some(gpui::accesskit::ActionData::Value(value)) = data {
                        let _ = entity.update(cx, |input, cx| {
                            let length = input.content.encode_utf16().count();
                            input.replace_text_in_range(Some(0..length), value, window, cx);
                        });
                    }
                }
            })
            .border_1()
            .border_color(t.line())
            .focus(move |s| {
                s.border_color(rgb(t.accent_ink))
                    .shadow(focus_ring(t.accent_ink))
            })
            .text_color(rgb(t.ink))
            .font_family(font_body())
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .bg(rgb(t.bg_sunken))
            .line_height(px(24.))
            .text_size(px(15.))
            .child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .bg(rgb(t.bg_sunken))
                    .child(TextElement { input: cx.entity() }),
            )
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

use crate::{
    particles,
    profiles::{Store, validate_note},
    riot::{self, AvailableUpdate, LeagueQueue, LeagueRole, LeagueRoles, Operation, Product},
};

#[derive(Clone)]
enum UiAction {
    Add,
    SaveCurrent,
    SignedIn,
    Save,
    Prepare,
    Delete(String),
    Launch(String, Product),
    ChangeAccount(String, Product),
    ChooseQueue(LeagueQueue),
    ToggleRolePicker(RoleSlot),
    PickRole(RoleSlot, LeagueRole),
    ToggleStartQueue,
    EditNote(String),
    SaveNote,
    ToggleTheme,
    Confirm,
    Cancel,
    OpenRelease,
    DismissUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoleSlot {
    First,
    Second,
}

#[derive(Clone)]
struct QueuePrompt {
    name: String,
    change: bool,
    start_queue: bool,
    roles: LeagueRoles,
    role_picker: Option<RoleSlot>,
}

#[derive(Clone, Copy, Debug)]
enum WindowControl {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AddAccountStep {
    #[default]
    Closed,
    Choose,
    SignIn,
    Name,
}

impl AddAccountStep {
    fn after_operation(self, operation: &Operation, succeeded: bool) -> Self {
        match (self, operation, succeeded) {
            (Self::Choose, Operation::Prepare, true) => Self::SignIn,
            (Self::Name, Operation::Save { .. }, true) => Self::Closed,
            _ => self,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonKind {
    Primary,
    Outline,
    Danger,
    DangerOutline,
    League,
    Valorant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Icon {
    Plus,
    Refresh,
    Play,
    Trash,
    Check,
    ArrowRight,
    Close,
    Minimize,
    Maximize,
    Restore,
    Sun,
    Moon,
    Note,
}

#[derive(Clone, Copy)]
struct AppHue {
    fill: u32,
    ink_light: u32,
    ink_dark: u32,
}

const LOGO_MARK: u32 = 0x4e7bfb;
const ON_HUE: u32 = 0x000000;
// Brightened League of Legends logo blue and VALORANT logo red.
const LEAGUE_BLUE: u32 = 0x2ea5fa;
const VALORANT_RED: u32 = 0xff4655;
const BRAND_INK: u32 = 0x101014;

const APP_HUES: [AppHue; 6] = [
    AppHue {
        fill: 0x2f7bf5,
        ink_light: 0x1a5bc4,
        ink_dark: 0x7fb0ff,
    },
    AppHue {
        fill: 0xe8573f,
        ink_light: 0xb83a24,
        ink_dark: 0xff8a70,
    },
    AppHue {
        fill: 0x8b5cf6,
        ink_light: 0x6a3fd6,
        ink_dark: 0xb69cff,
    },
    AppHue {
        fill: 0xf2a516,
        ink_light: 0x8a5800,
        ink_dark: 0xffc14d,
    },
    AppHue {
        fill: 0xe8204f,
        ink_light: 0xb70228,
        ink_dark: 0xf23a62,
    },
    AppHue {
        fill: 0x7bb51c,
        ink_light: 0x457008,
        ink_dark: 0xa5d95a,
    },
];

impl AppHue {
    fn ink(self, dark: bool) -> u32 {
        if dark { self.ink_dark } else { self.ink_light }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Theme {
    dark: bool,
    bg: u32,
    bg_raised: u32,
    bg_sunken: u32,
    ink: u32,
    ink_strong: u32,
    pub(crate) accent: u32,
    accent_ink: u32,
    invert_bg: u32,
    invert_fg: u32,
    danger: u32,
    on_danger: u32,
}

impl Theme {
    fn from_appearance(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                bg: 0x121316,
                bg_raised: 0x101014,
                bg_sunken: 0x060607,
                ink: 0xf2f1ee,
                ink_strong: 0xffffff,
                accent: 0x2d81ff,
                accent_ink: 0x74aaff,
                invert_bg: 0xffffff,
                invert_fg: 0x0b0b0c,
                danger: 0xff6259,
                on_danger: 0x101014,
            }
        } else {
            Self {
                dark,
                bg: 0xf2f1ee,
                bg_raised: 0xfaf9f7,
                bg_sunken: 0xe9e8e4,
                ink: 0x101014,
                ink_strong: 0x000000,
                accent: 0x2d81ff,
                accent_ink: 0x1659c4,
                invert_bg: 0x101014,
                invert_fg: 0xf2f1ee,
                danger: 0xb3261e,
                on_danger: 0xffffff,
            }
        }
    }

    pub(crate) fn from_window(window: &Window) -> Self {
        Self::from_appearance(matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ))
    }

    fn muted(self) -> gpui::Rgba {
        rgb(self.ink).opacity(if self.dark { 0.60 } else { 0.62 })
    }

    fn faint(self) -> gpui::Rgba {
        rgb(self.ink).opacity(if self.dark { 0.38 } else { 0.42 })
    }

    fn line(self) -> gpui::Rgba {
        rgb(self.ink).opacity(if self.dark { 0.15 } else { 0.16 })
    }

    fn line_strong(self) -> gpui::Rgba {
        rgb(self.ink).opacity(0.40)
    }
}

static FONTS_LOADED: AtomicBool = AtomicBool::new(false);

fn register_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(&include_bytes!("../assets/fonts/Archivo-Medium.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Archivo-SemiBold.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Archivo-Bold.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-Regular.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-Medium.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-SemiBold.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/InstrumentSerif-Italic.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/GeistMono-Medium.ttf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/GeistMono-SemiBold.ttf")[..]),
    ];
    match cx.text_system().add_fonts(fonts) {
        Ok(()) => FONTS_LOADED.store(true, Ordering::Relaxed),
        Err(error) => log::error!("ui.fonts.unavailable error={error}; using system fallbacks"),
    }
}

fn font_display() -> &'static str {
    if FONTS_LOADED.load(Ordering::Relaxed) {
        "Archivo"
    } else {
        "Segoe UI"
    }
}

fn font_body() -> &'static str {
    if FONTS_LOADED.load(Ordering::Relaxed) {
        "Inter"
    } else {
        "Segoe UI"
    }
}

fn font_editorial() -> &'static str {
    if FONTS_LOADED.load(Ordering::Relaxed) {
        "Instrument Serif"
    } else {
        "Georgia"
    }
}

fn font_mono() -> &'static str {
    if FONTS_LOADED.load(Ordering::Relaxed) {
        "Geist Mono"
    } else {
        "Consolas"
    }
}

fn restore_window(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        unsafe {
            ShowWindowAsync(handle.hwnd.get() as _, SW_RESTORE);
        }
    }
}

fn focus_ring(color: u32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgb(color).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}

fn riot_id_parts(name: &str) -> (&str, Option<&str>) {
    match name.split_once('#') {
        Some((game, tag)) => (game, Some(tag)),
        None => (name, None),
    }
}

fn hud_label(text: impl Into<String>, color: gpui::Rgba) -> gpui::Div {
    div()
        .font_family(font_mono())
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_size(px(11.))
        .text_color(color)
        .child(text.into())
}

fn decode_role_icon(bytes: &[u8]) -> Arc<RenderImage> {
    let mut data = image::load_from_memory(bytes)
        .expect("embedded role icon should decode")
        .into_rgba8();
    // GPUI render images are BGRA.
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}

fn role_icon(role: LeagueRole, blue: bool) -> Arc<RenderImage> {
    static ICONS: OnceLock<[(Arc<RenderImage>, Arc<RenderImage>); 6]> = OnceLock::new();
    let icons = ICONS.get_or_init(|| {
        [
            (
                decode_role_icon(include_bytes!("role-icons/top.png")),
                decode_role_icon(include_bytes!("role-icons/top-blue.png")),
            ),
            (
                decode_role_icon(include_bytes!("role-icons/jungle.png")),
                decode_role_icon(include_bytes!("role-icons/jungle-blue.png")),
            ),
            (
                decode_role_icon(include_bytes!("role-icons/middle.png")),
                decode_role_icon(include_bytes!("role-icons/middle-blue.png")),
            ),
            (
                decode_role_icon(include_bytes!("role-icons/bottom.png")),
                decode_role_icon(include_bytes!("role-icons/bottom-blue.png")),
            ),
            (
                decode_role_icon(include_bytes!("role-icons/utility.png")),
                decode_role_icon(include_bytes!("role-icons/utility-blue.png")),
            ),
            (
                decode_role_icon(include_bytes!("role-icons/fill.png")),
                decode_role_icon(include_bytes!("role-icons/fill-blue.png")),
            ),
        ]
    });
    let index = match role {
        LeagueRole::Top => 0,
        LeagueRole::Jungle => 1,
        LeagueRole::Mid => 2,
        LeagueRole::Bottom => 3,
        LeagueRole::Support => 4,
        LeagueRole::Fill => 5,
    };
    let (gold, blue_icon) = &icons[index];
    if blue {
        blue_icon.clone()
    } else {
        gold.clone()
    }
}

fn icon(kind: Icon, size: f32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let unit = bounds.size.width.as_f32() / 16.;
            let p = |x: f32, y: f32| bounds.origin + point(px(x * unit), px(y * unit));
            let mut path = gpui::PathBuilder::stroke(px(2. * unit)).with_style(PathStyle::Stroke(
                StrokeOptions {
                    line_width: 2. * unit,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    miter_limit: 10.,
                },
            ));
            match kind {
                Icon::Plus => {
                    path.move_to(p(8., 3.));
                    path.line_to(p(8., 13.));
                    path.move_to(p(3., 8.));
                    path.line_to(p(13., 8.));
                }
                Icon::Refresh => {
                    let (center_x, center_y, radius) = (8.0f32, 8.0f32, 4.8f32);
                    let start = -0.15 * std::f32::consts::PI;
                    let end = 1.35 * std::f32::consts::PI;
                    let steps = 24;
                    for step in 0..=steps {
                        let angle = start + (end - start) * step as f32 / steps as f32;
                        let x = center_x + radius * angle.cos();
                        let y = center_y + radius * angle.sin();
                        if step == 0 {
                            path.move_to(p(x, y));
                        } else {
                            path.line_to(p(x, y));
                        }
                    }
                    let dir_x = -end.sin();
                    let dir_y = end.cos();
                    let end_x = center_x + radius * end.cos();
                    let end_y = center_y + radius * end.sin();
                    let back_x = -dir_x * 2.4;
                    let back_y = -dir_y * 2.4;
                    let perp_x = -dir_y * 1.4;
                    let perp_y = dir_x * 1.4;
                    path.move_to(p(end_x + back_x + perp_x, end_y + back_y + perp_y));
                    path.line_to(p(end_x, end_y));
                    path.line_to(p(end_x + back_x - perp_x, end_y + back_y - perp_y));
                }
                Icon::Play => {
                    path.move_to(p(5., 3.5));
                    path.line_to(p(12.5, 8.));
                    path.line_to(p(5., 12.5));
                    path.close();
                }
                Icon::Trash => {
                    path.move_to(p(2.5, 4.5));
                    path.line_to(p(13.5, 4.5));
                    path.move_to(p(6., 4.5));
                    path.line_to(p(6., 3.));
                    path.line_to(p(10., 3.));
                    path.line_to(p(10., 4.5));
                    path.move_to(p(4., 4.5));
                    path.line_to(p(4.8, 13.));
                    path.line_to(p(11.2, 13.));
                    path.line_to(p(12., 4.5));
                    path.move_to(p(6.8, 7.));
                    path.line_to(p(6.8, 10.5));
                    path.move_to(p(9.2, 7.));
                    path.line_to(p(9.2, 10.5));
                }
                Icon::Check => {
                    path.move_to(p(3.5, 8.5));
                    path.line_to(p(6.5, 11.5));
                    path.line_to(p(12.5, 4.5));
                }
                Icon::ArrowRight => {
                    path.move_to(p(3., 8.));
                    path.line_to(p(13., 8.));
                    path.move_to(p(9., 4.));
                    path.line_to(p(13., 8.));
                    path.line_to(p(9., 12.));
                }
                Icon::Close => {
                    path.move_to(p(3., 3.));
                    path.line_to(p(13., 13.));
                    path.move_to(p(13., 3.));
                    path.line_to(p(3., 13.));
                }
                Icon::Minimize => {
                    path.move_to(p(3., 11.));
                    path.line_to(p(13., 11.));
                }
                Icon::Maximize => {
                    path.move_to(p(3., 3.));
                    path.line_to(p(13., 3.));
                    path.line_to(p(13., 13.));
                    path.line_to(p(3., 13.));
                    path.close();
                }
                Icon::Restore => {
                    path.move_to(p(5., 4.));
                    path.line_to(p(5., 2.));
                    path.line_to(p(14., 2.));
                    path.line_to(p(14., 11.));
                    path.line_to(p(12., 11.));
                    path.move_to(p(2., 5.));
                    path.line_to(p(11., 5.));
                    path.line_to(p(11., 14.));
                    path.line_to(p(2., 14.));
                    path.close();
                }
                Icon::Sun => {
                    for step in 0..=20 {
                        let angle = step as f32 / 20. * std::f32::consts::TAU;
                        let x = 8. + 3.2 * angle.cos();
                        let y = 8. + 3.2 * angle.sin();
                        if step == 0 {
                            path.move_to(p(x, y));
                        } else {
                            path.line_to(p(x, y));
                        }
                    }
                    path.close();
                    for step in 0..8 {
                        let angle = step as f32 / 8. * std::f32::consts::TAU;
                        let (cos, sin) = (angle.cos(), angle.sin());
                        path.move_to(p(8. + 5.6 * cos, 8. + 5.6 * sin));
                        path.line_to(p(8. + 7.2 * cos, 8. + 7.2 * sin));
                    }
                }
                Icon::Note => {
                    path.move_to(p(3., 13.));
                    path.line_to(p(4., 9.5));
                    path.line_to(p(10.5, 3.));
                    path.line_to(p(13., 5.5));
                    path.line_to(p(6.5, 12.));
                    path.close();
                    path.move_to(p(9., 4.5));
                    path.line_to(p(11.5, 7.));
                }
                Icon::Moon => {
                    path.move_to(p(8., 2.));
                    path.arc_to(
                        point(px(4. * unit), px(4. * unit)),
                        px(0.),
                        false,
                        false,
                        p(14., 8.),
                    );
                    path.arc_to(
                        point(px(6. * unit), px(6. * unit)),
                        px(0.),
                        true,
                        true,
                        p(8., 2.),
                    );
                    path.close();
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(size))
    .flex_shrink_0()
}

fn corner_tick(left: bool, color: gpui::Rgba) -> gpui::Div {
    let horizontal = div().absolute().top_0().h(px(1.)).w(px(11.)).bg(color);
    let vertical = div().absolute().top_0().h(px(11.)).w(px(1.)).bg(color);
    if left {
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(horizontal.left_0())
            .child(vertical.left_0())
    } else {
        div()
            .absolute()
            .top_0()
            .right_0()
            .child(horizontal.right_0())
            .child(vertical.right_0())
    }
}

fn launch_button(
    active: Option<(&str, Product)>,
    name: &str,
    product: Product,
) -> (UiAction, &'static str, Icon, bool) {
    if active.is_some_and(|(active_name, active_product)| {
        active_product == product && !active_name.eq_ignore_ascii_case(name)
    }) {
        (
            UiAction::ChangeAccount(name.to_owned(), product),
            "CHANGE ACCOUNT",
            Icon::Refresh,
            true,
        )
    } else {
        let (label, icon) = match product {
            Product::League => ("LAUNCH LEAGUE", Icon::Play),
            Product::Valorant => ("LAUNCH VALORANT", Icon::Play),
        };
        (
            UiAction::Launch(name.to_owned(), product),
            label,
            icon,
            false,
        )
    }
}

fn confirm_meta(operation: &Operation) -> (&'static str, &'static str, Icon, bool) {
    match operation {
        Operation::Save {
            overwrite: true, ..
        } => (
            "Overwrite saved account",
            "OVERWRITE ACCOUNT",
            Icon::Check,
            true,
        ),
        Operation::Save { .. } => ("Save account", "SAVE ACCOUNT", Icon::Check, false),
        Operation::Prepare => (
            "Prepare for new account",
            "PREPARE NEW ACCOUNT",
            Icon::ArrowRight,
            true,
        ),
        Operation::Delete(_) => ("Delete saved profile", "DELETE PROFILE", Icon::Trash, true),
        Operation::Launch { .. } | Operation::Resume { .. } => {
            ("Confirm action", "CONFIRM", Icon::Check, false)
        }
        Operation::SetNote { .. } => ("Profile note", "SAVE NOTE", Icon::Check, false),
    }
}

struct DragGhost {
    label: String,
    position: Point<Pixels>,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.position.x - px(40.))
            .pt(self.position.y - px(18.))
            .child(
                div()
                    .h(px(36.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(rgb(0x2d81ff))
                    .bg(rgb(0x101014))
                    .text_color(rgb(0xf2f1ee))
                    .font_family(font_mono())
                    .text_size(px(11.))
                    .child(self.label.clone()),
            )
    }
}

pub struct Switcher {
    focus: FocusHandle,
    dialog_cancel_focus: FocusHandle,
    dialog_primary_focus: FocusHandle,
    store: Option<Store>,
    profiles: Vec<String>,
    avatars: HashMap<String, Arc<Path>>,
    levels: HashMap<String, u32>,
    ranks: HashMap<String, String>,
    notes: HashMap<String, String>,
    particles: Option<Entity<particles::ParticleField>>,
    input: Entity<TextInput>,
    input_error: Option<String>,
    add_step: AddAccountStep,
    resolved_name: Option<String>,
    note_edit: Option<String>,
    queue_prompt: Option<QueuePrompt>,
    pending: Option<(Operation, String)>,
    update: Option<AvailableUpdate>,
    busy: bool,
    active_launch: Option<(String, Product)>,
    launch_stop: Option<Arc<AtomicBool>>,
    next_launch: Option<Operation>,
    dark_mode: Option<bool>,
    status: String,
    error: bool,
}

impl Switcher {
    fn theme(&self, window: &Window) -> Theme {
        self.dark_mode
            .map(Theme::from_appearance)
            .unwrap_or_else(|| Theme::from_window(window))
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let dialog_cancel_focus = cx.focus_handle();
        let dialog_primary_focus = cx.focus_handle();
        window.focus(&focus, cx);
        let input = cx.new(|cx| TextInput {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: "".into(),
            placeholder: "Profile note (optional)".into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            theme: None,
        });
        let (store, status, error) = match riot::store() {
            Ok(store) => (Some(store), "Loading profiles…".into(), false),
            Err(error) => (None, error.to_string(), true),
        };
        let mut view = Self {
            focus,
            dialog_cancel_focus,
            dialog_primary_focus,
            store,
            profiles: vec![],
            avatars: HashMap::new(),
            levels: HashMap::new(),
            ranks: HashMap::new(),
            notes: HashMap::new(),
            particles: (particles::ENABLED && !cx.reduce_motion())
                .then(|| cx.new(|_| particles::ParticleField::new())),
            input,
            input_error: None,
            add_step: AddAccountStep::Closed,
            resolved_name: None,
            note_edit: None,
            queue_prompt: None,
            pending: None,
            update: None,
            busy: false,
            active_launch: None,
            launch_stop: None,
            next_launch: None,
            dark_mode: None,
            status,
            error,
        };
        cx.observe(&view.input, |view, _, cx| {
            if view.input_error.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        view.run(None, cx);
        view.check_for_update(cx);
        let entity = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            entity
                .update(cx, |view, cx| view.allow_close(cx))
                .unwrap_or(true)
        });
        view
    }

    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy {
            log::info!("ui.close.blocked reason=operation_in_progress");
            self.status = "Keep qSwitch open until the operation and session backup finish. Close the game first if it is running.".into();
            cx.notify();
            false
        } else {
            true
        }
    }

    fn check_for_update(&self, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async { riot::check_for_update() });
        cx.spawn(async move |entity, cx| match task.await {
            Ok(Some(update)) => {
                log::info!("update.available version={}", update.version);
                let _ = entity.update(cx, |view, cx| {
                    view.update = Some(update);
                    cx.notify();
                });
            }
            Ok(None) => log::debug!("update.check.current"),
            Err(error) => log::debug!("update.check.failed error={error}"),
        })
        .detach();
    }

    fn window_control(
        &mut self,
        control: WindowControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        log::debug!("ui.window.control action={control:?}");
        match control {
            WindowControl::Minimize => window.minimize_window(),
            WindowControl::Maximize => {
                if window.is_maximized() {
                    restore_window(window);
                } else {
                    window.zoom_window();
                }
            }
            WindowControl::Close => {
                if self.allow_close(cx) {
                    window.remove_window();
                }
            }
        }
        cx.notify();
    }

    fn theme_button(&self, t: Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (label, icon_kind) = if t.dark {
            ("Switch to light mode", Icon::Sun)
        } else {
            ("Switch to dark mode", Icon::Moon)
        };
        div()
            .id("theme-toggle")
            .role(gpui::Role::Button)
            .aria_label(label)
            .focusable()
            .tab_stop(true)
            .size(px(48.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(t.line())
            .text_color(rgb(t.ink))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.invert_bg)).text_color(rgb(t.invert_fg)))
            .focus_visible(move |s| {
                s.border_color(rgb(t.accent_ink))
                    .shadow(focus_ring(t.accent_ink))
            })
            .on_click(cx.listener(|view, _, window, cx| {
                view.act(UiAction::ToggleTheme, window, cx);
            }))
            .on_key_down(
                cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        view.act(UiAction::ToggleTheme, window, cx);
                    }
                }),
            )
            .child(icon(icon_kind, 16.))
    }

    fn window_button(
        &self,
        control: WindowControl,
        window: &Window,
        t: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let maximized = window.is_maximized();
        let (id, label, area, icon_kind) = match control {
            WindowControl::Minimize => (
                "window-minimize",
                "Minimize window",
                gpui::WindowControlArea::Min,
                Icon::Minimize,
            ),
            WindowControl::Maximize => (
                "window-maximize",
                if maximized {
                    "Restore window"
                } else {
                    "Maximize window"
                },
                gpui::WindowControlArea::Max,
                if maximized {
                    Icon::Restore
                } else {
                    Icon::Maximize
                },
            ),
            WindowControl::Close => (
                "window-close",
                "Close window",
                gpui::WindowControlArea::Close,
                Icon::Close,
            ),
        };
        let (hover_bg, hover_fg) = if matches!(control, WindowControl::Close) {
            (t.danger, t.on_danger)
        } else {
            (t.invert_bg, t.invert_fg)
        };
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .focusable()
            .tab_stop(true)
            .window_control_area(area)
            .size(px(48.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(t.line())
            .text_color(rgb(t.ink))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover_bg)).text_color(rgb(hover_fg)))
            .focus(move |s| {
                s.border_color(rgb(t.accent_ink))
                    .shadow(focus_ring(t.accent_ink))
            })
            // Handle clicks here; leave native hit testing available for snap layouts.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                view.window_control(control, window, cx);
            }))
            .on_key_down(
                cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        view.window_control(control, window, cx);
                    }
                }),
            )
            .child(icon(icon_kind, 16.))
    }

    fn run(&mut self, operation: Option<Operation>, cx: &mut Context<Self>) {
        if self.busy {
            log::warn!("ui.work.ignored reason=busy");
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        self.busy = true;
        log::debug!(
            "ui.work.begin operation={} add_step={:?}",
            operation.is_some(),
            self.add_step
        );
        self.error = false;
        self.status = match &operation {
            Some(Operation::Launch {
                name,
                product,
                queue: Some(queue),
                start_queue,
                ..
            }) => {
                if *start_queue {
                    format!(
                        "Launching {} as {name} and entering the {} lobby, then starting the queue. Accept the ready check yourself. Keep qSwitch open.",
                        product.label(),
                        queue.label()
                    )
                } else {
                    format!(
                        "Launching {} as {name} and entering the {} lobby without starting the queue. Keep qSwitch open.",
                        product.label(),
                        queue.label()
                    )
                }
            }
            Some(Operation::Launch { name, product, .. }) => format!(
                "Launching {} as {name}. Tracking the game until exit, then backing up. Keep qSwitch open.",
                product.label()
            ),
            Some(Operation::Resume { name, product }) => format!(
                "Resuming tracking {} as {name} after an earlier close. Keep qSwitch open until the game exits, then the profile is backed up.",
                product.label()
            ),
            Some(_) => "Working… Closing Riot processes and updating local session data.".into(),
            None => "Loading profiles…".into(),
        };
        let completed_operation = operation.clone();
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(Operation::Launch { name, product, .. } | Operation::Resume { name, product }) =
            &operation
        {
            self.active_launch = Some((name.clone(), *product));
            self.launch_stop = Some(stop.clone());
        } else {
            self.active_launch = None;
            self.launch_stop = None;
        }
        let detect_resume = operation.is_none();
        // All process polling and filesystem work stays on the background executor.
        let task = cx.background_executor().spawn(async move {
            let result = operation
                .map(|op| riot::execute(&store, op, &stop))
                .transpose();
            let resume = if detect_resume {
                riot::detect_resume(&store)
            } else {
                (None, None)
            };
            let list = store.list();
            let mut avatars = HashMap::new();
            let mut levels = HashMap::new();
            let mut ranks = HashMap::new();
            let mut notes = HashMap::new();
            if let Ok(names) = &list {
                for name in names {
                    match store.avatar_path(name) {
                        Ok(Some(path)) => {
                            avatars.insert(name.clone(), Arc::<Path>::from(path));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            log::warn!("avatar.cached.unavailable profile={name:?} error={error}")
                        }
                    }
                    match store.league_level(name) {
                        Ok(Some(level)) => {
                            levels.insert(name.clone(), level);
                        }
                        Ok(None) => {}
                        Err(error) => {
                            log::warn!("level.cached.unavailable profile={name:?} error={error}")
                        }
                    }
                    match store.league_rank(name) {
                        Ok(Some(rank)) => {
                            ranks.insert(name.clone(), rank);
                        }
                        Ok(None) => {}
                        Err(error) => {
                            log::warn!("rank.cached.unavailable profile={name:?} error={error}")
                        }
                    }
                    match store.profile_note(name) {
                        Ok(Some(note)) => {
                            notes.insert(name.clone(), note);
                        }
                        Ok(None) => {}
                        Err(error) => {
                            log::warn!("note.cached.unavailable profile={name:?} error={error}")
                        }
                    }
                }
            }
            (result, list, avatars, levels, ranks, notes, resume)
        });
        cx.spawn(async move |entity, cx| {
            let (result, list, avatars, levels, ranks, notes, (resume, warning)) = task.await;
            let _ = entity.update(cx, |view, cx| {
                let succeeded = result.is_ok();
                view.busy = false;
                if matches!(
                    &completed_operation,
                    Some(Operation::Launch { .. } | Operation::Resume { .. })
                ) {
                    view.active_launch = None;
                    view.launch_stop = None;
                    view.queue_prompt = None;
                }
                view.avatars = avatars;
                view.levels = levels;
                view.ranks = ranks;
                view.notes = notes;
                if succeeded && matches!(&completed_operation, Some(Operation::Save { .. })) {
                    view.resolved_name = None;
                }
                if let Some(operation) = &completed_operation {
                    view.add_step = view.add_step.after_operation(operation, result.is_ok());
                }
                match result {
                    Ok(message) => {
                        view.status = message.unwrap_or_else(|| {
                            "Ready. Stay signed in must be checked when saving a Riot account."
                                .into()
                        })
                    }
                    Err(error) => {
                        log::error!("ui.work.failed error={error}");
                        view.error = true;
                        view.status = error.to_string();
                    }
                }
                match list {
                    Ok(profiles) => view.profiles = profiles,
                    Err(error) => {
                        log::error!("ui.profiles.list.failed error={error}");
                        view.error = true;
                        view.status
                            .push_str(&format!(" Could not list profiles: {error}"));
                    }
                }
                if let Some(warning) = warning {
                    log::warn!("ui.launch.warning message={warning}");
                    view.error = true;
                    view.status = warning;
                }
                if succeeded {
                    if let Some(next) = view.next_launch.take() {
                        view.run(Some(next), cx);
                    } else if let Some(operation) = resume {
                        view.run(Some(operation), cx);
                    }
                } else {
                    view.next_launch = None;
                }
                log::debug!(
                    "ui.work.end add_step={:?} profiles={} error={}",
                    view.add_step,
                    view.profiles.len(),
                    view.error
                );
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn drop_profile(&mut self, dragged: &str, target: &str, cx: &mut Context<Self>) {
        let Some(from) = self.profiles.iter().position(|name| name == dragged) else {
            return;
        };
        let Some(to) = self.profiles.iter().position(|name| name == target) else {
            return;
        };
        if from == to {
            return;
        }
        let name = self.profiles.remove(from);
        self.profiles.insert(to, name);
        log::info!("profiles.reorder profile={dragged:?} target={target:?}");
        if let Some(store) = &self.store {
            match store.save_order(&self.profiles) {
                Ok(()) => {
                    self.error = false;
                    self.status = "Profile order updated.".into();
                }
                Err(error) => {
                    log::error!("profiles.order.save.failed error={error}");
                    self.error = true;
                    self.status = format!("Profile order changed, but could not be saved: {error}");
                }
            }
        }
        cx.notify();
    }

    fn resolve_account_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = false;
        self.input_error = None;
        self.status = "Reading the signed-in Riot ID…".into();
        let task = cx
            .background_executor()
            .spawn(async { riot::current_account_name() });
        cx.spawn_in(window, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |view, window, cx| {
                view.busy = false;
                match result {
                    Ok(name) => {
                        view.resolved_name = Some(name.clone());
                        view.add_step = AddAccountStep::Name;
                        view.error = false;
                        view.status = format!(
                            "Riot ID {name} detected. Add an optional note, then choose Save account."
                        );
                        window.focus(&view.input.focus_handle(cx), cx);
                    }
                    Err(error) => {
                        log::error!("account.riot_id.failed error={error}");
                        view.error = true;
                        view.status = format!("Could not read the Riot ID: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn act(&mut self, action: UiAction, window: &mut Window, cx: &mut Context<Self>) {
        log::debug!(
            "ui.action name={} add_step={:?} busy={} confirmation={}",
            match &action {
                UiAction::Add => "add_account",
                UiAction::SaveCurrent => "save_current_login",
                UiAction::SignedIn => "signed_in",
                UiAction::Save => "save_account",
                UiAction::Prepare => "prepare_new_account",
                UiAction::Delete(_) => "delete_profile",
                UiAction::Launch(_, _) => "launch_game",
                UiAction::ChangeAccount(_, _) => "change_account",
                UiAction::ChooseQueue(_) => "choose_queue",
                UiAction::ToggleRolePicker(_) => "toggle_role_picker",
                UiAction::PickRole(_, _) => "pick_role",
                UiAction::ToggleStartQueue => "toggle_start_queue",
                UiAction::EditNote(_) => "edit_note",
                UiAction::SaveNote => "save_note",
                UiAction::ToggleTheme => "toggle_theme",
                UiAction::Confirm => "confirm",
                UiAction::Cancel => "cancel",
                UiAction::OpenRelease => "open_release",
                UiAction::DismissUpdate => "dismiss_update",
            },
            self.add_step,
            self.busy,
            self.pending.is_some()
        );
        if (self.busy
            && !matches!(
                action,
                UiAction::ChangeAccount(_, _)
                    | UiAction::ChooseQueue(_)
                    | UiAction::ToggleRolePicker(_)
                    | UiAction::PickRole(_, _)
                    | UiAction::ToggleStartQueue
                    | UiAction::ToggleTheme
            )
            && !(matches!(action, UiAction::Cancel) && self.queue_prompt.is_some()))
            || (self.pending.is_some()
                && !matches!(
                    action,
                    UiAction::Confirm | UiAction::Cancel | UiAction::ToggleTheme
                ))
            || (self.queue_prompt.is_some()
                && !matches!(
                    action,
                    UiAction::ChooseQueue(_)
                        | UiAction::ToggleRolePicker(_)
                        | UiAction::PickRole(_, _)
                        | UiAction::ToggleStartQueue
                        | UiAction::Cancel
                        | UiAction::ToggleTheme
                ))
        {
            log::debug!("ui.action.ignored reason=busy_or_confirmation");
            return;
        }
        match action {
            UiAction::Add
                if self.add_step == AddAccountStep::Closed && self.note_edit.is_none() =>
            {
                self.input.update(cx, |input, cx| {
                    let length = input.content.encode_utf16().count();
                    input.replace_text_in_range(Some(0..length), "", window, cx);
                });
                self.add_step = AddAccountStep::Choose;
                self.resolved_name = None;
                self.input_error = None;
                self.error = false;
                self.status = "Choose how to add a Riot account.".into();
                window.focus(&self.dialog_primary_focus, cx);
            }
            UiAction::SaveCurrent if self.add_step == AddAccountStep::Choose => {
                self.resolve_account_name(window, cx);
            }
            UiAction::SignedIn if self.add_step == AddAccountStep::SignIn => {
                self.resolve_account_name(window, cx);
            }
            UiAction::Cancel => {
                if self.queue_prompt.take().is_none() && self.pending.take().is_none() {
                    if self.note_edit.take().is_some() {
                        self.input_error = None;
                    } else {
                        self.add_step = AddAccountStep::Closed;
                        self.input_error = None;
                        self.resolved_name = None;
                    }
                }
                if self.note_edit.is_some() {
                    window.focus(&self.focus, cx);
                } else {
                    match self.add_step {
                        AddAccountStep::Name => window.focus(&self.input.focus_handle(cx), cx),
                        AddAccountStep::Choose | AddAccountStep::SignIn => {
                            window.focus(&self.dialog_primary_focus, cx)
                        }
                        AddAccountStep::Closed => window.focus(&self.focus, cx),
                    }
                }
            }
            UiAction::EditNote(name)
                if self.add_step == AddAccountStep::Closed && self.note_edit.is_none() =>
            {
                let existing = self.notes.get(&name).cloned().unwrap_or_default();
                self.input.update(cx, |input, cx| {
                    let length = input.content.encode_utf16().count();
                    input.replace_text_in_range(Some(0..length), existing.as_str(), window, cx);
                });
                self.note_edit = Some(name.clone());
                self.input_error = None;
                self.error = false;
                self.status = format!("Edit the note for {name}. Leave it empty to remove it.");
                window.focus(&self.input.focus_handle(cx), cx);
            }
            UiAction::SaveNote if self.note_edit.is_some() => {
                let name = self.note_edit.clone().unwrap_or_default();
                let note = match validate_note(&self.input.read(cx).content) {
                    Ok(note) => note,
                    Err(error) => {
                        log::warn!("account.note.rejected error={error}");
                        self.error = true;
                        self.status = error.to_string();
                        self.input_error = Some(error.to_string());
                        window.focus(&self.input.focus_handle(cx), cx);
                        cx.notify();
                        return;
                    }
                };
                self.note_edit = None;
                self.input_error = None;
                window.focus(&self.focus, cx);
                self.run(Some(Operation::SetNote { name, note }), cx);
            }
            UiAction::Save if self.add_step == AddAccountStep::Name => {
                let Some(name) = self.resolved_name.clone() else {
                    self.error = true;
                    self.status = "Read the signed-in Riot ID before saving.".into();
                    cx.notify();
                    return;
                };
                let note = match validate_note(&self.input.read(cx).content) {
                    Ok(note) => note,
                    Err(error) => {
                        log::warn!("account.note.rejected error={error}");
                        self.error = true;
                        self.status = error.to_string();
                        self.input_error = Some(error.to_string());
                        window.focus(&self.input.focus_handle(cx), cx);
                        cx.notify();
                        return;
                    }
                };
                self.input_error = None;
                let overwrite = self
                    .profiles
                    .iter()
                    .any(|n| n.to_uppercase() == name.to_uppercase());
                let operation = Operation::Save {
                    name: name.clone(),
                    note,
                    overwrite,
                };
                if overwrite {
                    self.pending = Some((
                        operation,
                        format!(
                            "Overwrite saved account {name} with the current Riot login? Its saved session and note will be replaced."
                        ),
                    ));
                    window.focus(&self.dialog_cancel_focus, cx);
                } else {
                    window.focus(&self.focus, cx);
                    self.run(Some(operation), cx);
                }
            }
            UiAction::Prepare if self.add_step == AddAccountStep::Choose => {
                self.pending = Some((Operation::Prepare, "Close Riot processes and clear the active local login to sign into another account? Saved accounts stay intact. If you have not saved the current login yet, cancel and choose Save current login first.".into()));
                window.focus(&self.dialog_cancel_focus, cx);
            }
            UiAction::Delete(name) if self.add_step == AddAccountStep::Closed => {
                self.pending = Some((
                    Operation::Delete(name.clone()),
                    format!(
                        "Close Riot processes and delete saved profile {name}? This removes its local session backup. The active Riot session stays intact."
                    ),
                ));
                window.focus(&self.dialog_cancel_focus, cx);
            }
            UiAction::Confirm => {
                if let Some((operation, _)) = self.pending.take() {
                    window.focus(&self.focus, cx);
                    self.run(Some(operation), cx);
                }
            }
            UiAction::Launch(name, product)
                if self.add_step == AddAccountStep::Closed
                    && self.note_edit.is_none()
                    && self.queue_prompt.is_none() =>
            {
                if product == Product::League {
                    self.queue_prompt = Some(QueuePrompt {
                        name,
                        change: false,
                        start_queue: false,
                        roles: LeagueRoles::default(),
                        role_picker: None,
                    });
                    window.focus(&self.dialog_primary_focus, cx);
                } else {
                    self.run(
                        Some(Operation::Launch {
                            name,
                            product,
                            queue: None,
                            roles: LeagueRoles::default(),
                            start_queue: false,
                        }),
                        cx,
                    )
                }
            }
            UiAction::ChangeAccount(name, product)
                if self.add_step == AddAccountStep::Closed
                    && self.note_edit.is_none()
                    && self.queue_prompt.is_none()
                    && self.active_launch.as_ref().map(|(_, p)| *p) == Some(product) =>
            {
                if product == Product::League {
                    self.queue_prompt = Some(QueuePrompt {
                        name,
                        change: true,
                        start_queue: false,
                        roles: LeagueRoles::default(),
                        role_picker: None,
                    });
                    window.focus(&self.dialog_primary_focus, cx);
                } else if let Some(stop) = &self.launch_stop {
                    log::info!(
                        "game.switch.request profile={name:?} product={}",
                        product.label()
                    );
                    stop.store(true, Ordering::Relaxed);
                    self.next_launch = Some(Operation::Launch {
                        name: name.clone(),
                        product,
                        queue: None,
                        roles: LeagueRoles::default(),
                        start_queue: false,
                    });
                    self.error = false;
                    self.status = format!(
                        "Closing {} and Riot Client to switch to {name}…",
                        product.label()
                    );
                }
            }
            UiAction::ToggleRolePicker(slot) => {
                if let Some(prompt) = &mut self.queue_prompt {
                    prompt.role_picker = (prompt.role_picker != Some(slot)).then_some(slot);
                    log::info!("game.queue.role_picker slot={slot:?}");
                }
            }
            UiAction::PickRole(slot, role) => {
                if let Some(prompt) = &mut self.queue_prompt {
                    prompt.roles.select(slot == RoleSlot::First, role);
                    prompt.role_picker = None;
                    log::info!(
                        "game.queue.roles first={} second={}",
                        prompt.roles.first.label(),
                        prompt.roles.second.label()
                    );
                }
            }
            UiAction::ToggleStartQueue => {
                if let Some(prompt) = &mut self.queue_prompt {
                    prompt.start_queue = !prompt.start_queue;
                    log::info!("game.queue.start_toggle enabled={}", prompt.start_queue);
                }
            }
            UiAction::ChooseQueue(queue) => {
                let Some(prompt) = self.queue_prompt.take() else {
                    return;
                };
                let operation = Operation::Launch {
                    name: prompt.name.clone(),
                    product: Product::League,
                    queue: Some(queue),
                    roles: prompt.roles,
                    start_queue: prompt.start_queue,
                };
                if prompt.change {
                    if let Some(stop) = &self.launch_stop {
                        log::info!(
                            "game.switch.request profile={:?} product={} queue={} start_queue={}",
                            prompt.name,
                            Product::League.label(),
                            queue.id(),
                            prompt.start_queue
                        );
                        stop.store(true, Ordering::Relaxed);
                        self.next_launch = Some(operation);
                        self.error = false;
                        self.status = format!(
                            "Closing League and Riot Client to switch to {}…",
                            prompt.name
                        );
                    }
                } else if !self.busy {
                    self.run(Some(operation), cx);
                }
            }
            UiAction::ToggleTheme => {
                let dark = !self.theme(window).dark;
                self.dark_mode = Some(dark);
                log::info!("ui.theme.toggle dark={dark}");
                self.input.update(cx, |input, _| {
                    input.theme = Some(Theme::from_appearance(dark))
                });
            }
            UiAction::OpenRelease => {
                if let Some(update) = self.update.clone() {
                    log::info!("update.open version={}", update.version);
                    match riot::open_url(&update.url) {
                        Ok(()) => {
                            self.error = false;
                            self.status =
                                format!("Opened the release page for {}.", update.version);
                        }
                        Err(error) => {
                            log::error!("update.open.failed error={error}");
                            self.error = true;
                            self.status = format!("Could not open the release page: {error}");
                        }
                    }
                }
            }
            UiAction::DismissUpdate => {
                self.update = None;
                log::info!("update.dismissed");
            }
            _ => {
                log::debug!("ui.action.ignored reason=inapplicable_step");
                return;
            }
        }
        log::debug!(
            "ui.action.complete add_step={:?} confirmation={}",
            self.add_step,
            self.pending.is_some()
        );
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        icon_kind: Option<Icon>,
        kind: ButtonKind,
        action: UiAction,
        enabled: bool,
        focus_handle: Option<&FocusHandle>,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (fill, fg, border, hover_fill, hover_fg, hover_border) = match kind {
            ButtonKind::Primary => (
                rgb(t.invert_bg),
                rgb(t.invert_fg),
                rgb(t.invert_bg),
                rgb(t.invert_bg),
                rgb(t.invert_fg),
                rgb(t.invert_bg),
            ),
            ButtonKind::Outline => (
                rgb(t.bg),
                rgb(t.ink),
                t.line_strong(),
                rgb(t.invert_bg),
                rgb(t.invert_fg),
                rgb(t.invert_bg),
            ),
            ButtonKind::Danger => (
                rgb(t.danger),
                rgb(t.on_danger),
                rgb(t.danger),
                rgb(t.danger),
                rgb(t.on_danger),
                rgb(t.danger),
            ),
            ButtonKind::DangerOutline => (
                rgb(t.bg),
                rgb(t.danger),
                rgb(t.danger),
                rgb(t.danger),
                rgb(t.on_danger),
                rgb(t.danger),
            ),
            ButtonKind::League => (
                rgb(LEAGUE_BLUE),
                rgb(BRAND_INK),
                rgb(LEAGUE_BLUE),
                rgb(LEAGUE_BLUE),
                rgb(BRAND_INK),
                rgb(LEAGUE_BLUE),
            ),
            ButtonKind::Valorant => (
                rgb(VALORANT_RED),
                rgb(BRAND_INK),
                rgb(VALORANT_RED),
                rgb(VALORANT_RED),
                rgb(BRAND_INK),
                rgb(VALORANT_RED),
            ),
        };
        let opacity_hover = matches!(
            kind,
            ButtonKind::Primary | ButtonKind::Danger | ButtonKind::League | ButtonKind::Valorant
        );
        let key_action = action.clone();
        let icon_only = label.is_empty();
        let accessible_label = match &action {
            UiAction::Launch(name, product) => format!("Launch {} as {name}", product.label()),
            UiAction::ChangeAccount(name, product) => {
                format!("Change {} account to {name}", product.label())
            }
            UiAction::Delete(name) => format!("Delete profile {name}"),
            UiAction::EditNote(name) => format!("Edit note for {name}"),
            _ => label.to_owned(),
        };
        let button = div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(accessible_label)
            .when(!enabled, |b| {
                b.aria_description("Unavailable while another action is active.")
            })
            .tab_stop(enabled)
            .flex()
            .items_center()
            .justify_center()
            .when(!icon_only, |b| b.gap_2().px(px(24.)))
            .when(icon_only, |b| b.w(px(48.)))
            .h(px(48.))
            .border_1()
            .border_color(border)
            .bg(fill)
            .text_color(fg)
            .font_family(font_mono())
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(px(11.))
            .whitespace_nowrap()
            .opacity(if enabled { 1. } else { 0.42 });
        let button = if let Some(icon_kind) = icon_kind {
            button.child(icon(icon_kind, 16.))
        } else {
            button
        };
        let button = if icon_only {
            button
        } else {
            button.child(label)
        };
        button.when(enabled, |button| {
            let button = if let Some(handle) = focus_handle {
                button.track_focus(handle)
            } else {
                button.focusable()
            };
            button
                .cursor_pointer()
                .hover(move |s| {
                    let s = s
                        .bg(hover_fill)
                        .text_color(hover_fg)
                        .border_color(hover_border);
                    if opacity_hover { s.opacity(0.85) } else { s }
                })
                .focus(move |s| {
                    s.border_color(rgb(t.accent_ink))
                        .shadow(focus_ring(t.accent_ink))
                })
                .on_click(
                    cx.listener(move |view, _, window, cx| view.act(action.clone(), window, cx)),
                )
                .on_key_down(
                    cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            view.act(key_action.clone(), window, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
        })
    }

    fn titlebar(&self, window: &Window, t: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        let count = self.profiles.len();
        let count_label = if count == 0 {
            "NO ACCOUNTS SAVED".to_string()
        } else {
            format!("{count:02} SAVED")
        };
        div()
            .id("titlebar")
            .role(gpui::Role::Toolbar)
            .aria_label("Window controls")
            .h(px(48.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(t.line())
            .bg(rgb(t.bg))
            .child(
                div()
                    .id("window-drag")
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .h_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .child(
                        div()
                            .relative()
                            .size(px(18.))
                            .flex_shrink_0()
                            .border_1()
                            .border_color(t.line_strong())
                            .child(
                                div()
                                    .absolute()
                                    .right(px(2.))
                                    .bottom(px(2.))
                                    .size(px(8.))
                                    .bg(rgb(LOGO_MARK)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(font_display())
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_size(px(16.))
                            .child("qSwitch"),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(t.line()))
                    .child(hud_label("RIOT ACCOUNT PROFILES", t.muted()))
                    .child(div().flex_1())
                    .child(hud_label(count_label, t.faint())),
            )
            .child(self.theme_button(t, cx))
            .child(self.window_button(WindowControl::Minimize, window, t, cx))
            .child(self.window_button(WindowControl::Maximize, window, t, cx))
            .child(self.window_button(WindowControl::Close, window, t, cx))
            .into_any_element()
    }

    fn profile_row(
        &self,
        index: usize,
        name: &str,
        available: bool,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let hue = APP_HUES[index % APP_HUES.len()];
        let hue_ink = hue.ink(t.dark);
        let group: SharedString = format!("profile-{index}").into();
        let placeholder = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(font_mono())
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .bg(rgb(hue.fill))
                .text_color(rgb(ON_HUE))
                .child(format!("{:02}", index + 1))
                .into_any_element()
        };
        let avatar = match self.avatars.get(name) {
            Some(path) => gpui::img(path.clone())
                .size_full()
                .object_fit(gpui::ObjectFit::Cover)
                .with_fallback(placeholder)
                .into_any_element(),
            None => placeholder(),
        };
        let level = self.levels.get(name).copied();
        let accessible_label = match level {
            Some(level) => format!("{name}. League level {level}"),
            None => name.to_owned(),
        };
        let (game_name, tag) = riot_id_parts(name);
        let mut name_line = div().flex().items_baseline().gap_1().min_w(px(0.)).child(
            div()
                .font_family(font_display())
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(26.))
                .line_height(px(30.))
                .text_color(rgb(t.ink))
                .truncate()
                .group_hover(group.clone(), move |s| s.text_color(rgb(hue_ink)))
                .child(game_name.to_owned()),
        );
        if let Some(tag) = tag {
            name_line = name_line.child(
                div()
                    .font_family(font_display())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(26.))
                    .line_height(px(30.))
                    .text_color(t.muted())
                    .truncate()
                    .child(format!("#{tag}")),
            );
        }
        if let Some(note) = self.notes.get(name) {
            name_line = name_line.child(
                div()
                    .ml(px(6.))
                    .font_family(font_body())
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(t.muted())
                    .truncate()
                    .child(note.clone()),
            );
        }
        let name_column = div()
            .flex_1()
            .min_w(px(140.))
            .flex()
            .flex_col()
            .gap_1()
            .child(name_line);
        let name_column = match level {
            Some(level) => {
                let meta = div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(hud_label(format!("LEAGUE LVL {level}"), t.muted()));
                let meta = match self.ranks.get(name) {
                    Some(rank) => meta
                        .child(
                            div()
                                .font_family(font_mono())
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_size(px(16.))
                                .line_height(px(16.))
                                .text_color(t.muted())
                                .child("·"),
                        )
                        .child(hud_label(rank.to_uppercase(), t.muted())),
                    None => meta,
                };
                name_column.child(meta)
            }
            None => name_column,
        };
        div()
            .id(("profile", index))
            .when(available, |row| {
                let target = name.to_owned();
                row.on_drop(cx.listener(move |view, dragged: &String, _, cx| {
                    view.drop_profile(dragged, &target, cx);
                }))
            })
            .role(gpui::Role::ListItem)
            .aria_label(accessible_label)
            .group(group.clone())
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .px(px(40.))
            .py(px(18.))
            .border_b_1()
            .border_color(t.line())
            .hover(move |s| s.bg(rgb(t.bg_sunken)))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(rgb(hue.fill))
                    .opacity(0.)
                    .group_hover(group.clone(), |s| s.opacity(1.)),
            )
            .child(
                div()
                    .id(("profile-handle", index))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(24.))
                    .px(px(8.))
                    .flex_shrink_0()
                    .bg(rgb(hue.fill))
                    .text_color(rgb(ON_HUE))
                    .font_family(font_mono())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(11.))
                    .when(available, |handle| {
                        handle.cursor_move().on_drag(
                            name.to_owned(),
                            |label: &String, position, _, cx| {
                                cx.new(|_| DragGhost {
                                    label: label.clone(),
                                    position,
                                })
                            },
                        )
                    })
                    .child(format!("{:02}", index + 1)),
            )
            .child(
                div()
                    .size(px(52.))
                    .flex_shrink_0()
                    .border_1()
                    .border_color(t.line())
                    .overflow_hidden()
                    .child(avatar),
            )
            .child(name_column)
            .child({
                let active = self
                    .active_launch
                    .as_ref()
                    .map(|(active_name, product)| (active_name.as_str(), *product));
                let switch_ready = self.pending.is_none()
                    && self.note_edit.is_none()
                    && self.queue_prompt.is_none()
                    && self.add_step == AddAccountStep::Closed
                    && self.store.is_some();
                let (league_action, league_label, league_icon, league_change) =
                    launch_button(active, name, Product::League);
                let (val_action, val_label, val_icon, val_change) =
                    launch_button(active, name, Product::Valorant);
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(self.button(
                        ("note", index),
                        "",
                        Some(Icon::Note),
                        ButtonKind::Outline,
                        UiAction::EditNote(name.to_owned()),
                        available,
                        None,
                        t,
                        cx,
                    ))
                    .child(self.button(
                        ("league", index),
                        league_label,
                        Some(league_icon),
                        ButtonKind::League,
                        league_action,
                        if league_change {
                            switch_ready
                        } else {
                            available
                        },
                        None,
                        t,
                        cx,
                    ))
                    .child(self.button(
                        ("valorant", index),
                        val_label,
                        Some(val_icon),
                        ButtonKind::Valorant,
                        val_action,
                        if val_change { switch_ready } else { available },
                        None,
                        t,
                        cx,
                    ))
                    .child(self.button(
                        ("delete", index),
                        "DELETE",
                        Some(Icon::Trash),
                        ButtonKind::DangerOutline,
                        UiAction::Delete(name.to_owned()),
                        available,
                        None,
                        t,
                        cx,
                    ))
            })
            .into_any_element()
    }

    fn profile_list(&self, available: bool, t: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        let mut list = div()
            .id("profiles")
            .role(gpui::Role::List)
            .aria_label("Saved profiles")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if self.profiles.is_empty() {
            list = list.child(
                div()
                    .h_full()
                    .min_h(px(280.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(40.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(520.))
                            .border_1()
                            .border_color(t.line())
                            .bg(rgb(t.bg_raised))
                            .p(px(32.))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(hud_label("00 / ACCOUNTS", t.faint()))
                            .child(
                                div()
                                    .font_family(font_display())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(30.))
                                    .line_height(px(34.))
                                    .text_color(rgb(t.ink_strong))
                                    .child("No accounts saved."),
                            )
                            .child(
                                div()
                                    .font_family(font_body())
                                    .text_size(px(15.))
                                    .line_height(px(24.))
                                    .text_color(t.muted())
                                    .child("Add your current Riot login, or sign into another account and save it here. Session files stay on this PC."),
                            )
                            .child(div().pt_2().child(self.button(
                                "empty-add",
                                "ADD ACCOUNT",
                                Some(Icon::Plus),
                                ButtonKind::Primary,
                                UiAction::Add,
                                available,
                                None,
                                t,
                                cx,
                            ))),
                    ),
            );
        } else {
            for (index, name) in self.profiles.iter().enumerate() {
                list = list.child(self.profile_row(index, name, available, t, cx));
            }
        }
        list.into_any_element()
    }

    fn update_banner(
        &self,
        update: &AvailableUpdate,
        enabled: bool,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .id("update-banner")
            .role(gpui::Role::Banner)
            .aria_label(format!("Update available: {}", update.version))
            .flex_shrink_0()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_3()
            .px(px(40.))
            .py(px(12.))
            .border_b_1()
            .border_color(t.line())
            .bg(rgb(t.bg_sunken))
            .child(div().size(px(8.)).flex_shrink_0().bg(rgb(t.accent_ink)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(hud_label(
                        format!("UPDATE AVAILABLE · {}", update.version),
                        rgb(t.accent_ink),
                    ))
                    .child(
                        div()
                            .font_family(font_body())
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(t.muted())
                            .child(format!(
                                "A newer qSwitch release is available. You are running v{}.",
                                env!("CARGO_PKG_VERSION")
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(self.button(
                        "update-open",
                        "OPEN RELEASE",
                        Some(Icon::ArrowRight),
                        ButtonKind::Primary,
                        UiAction::OpenRelease,
                        enabled,
                        None,
                        t,
                        cx,
                    ))
                    .child(self.button(
                        "update-later",
                        "LATER",
                        None,
                        ButtonKind::Outline,
                        UiAction::DismissUpdate,
                        enabled,
                        None,
                        t,
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn status_bar(&self, t: Theme) -> gpui::AnyElement {
        let (label, color, message_color) = if self.error {
            ("ERROR", rgb(t.danger), rgb(t.danger))
        } else if self.busy {
            ("BUSY", rgb(t.accent_ink), t.muted())
        } else {
            ("READY", t.muted(), t.muted())
        };
        div()
            .id("status")
            .role(gpui::Role::Status)
            .aria_label(self.status.clone())
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap_3()
            .px(px(40.))
            .py(px(12.))
            .border_t_1()
            .border_color(t.line())
            .bg(rgb(t.bg))
            .child(div().mt(px(5.)).size(px(8.)).flex_shrink_0().bg(color))
            .child(
                div()
                    .font_family(font_mono())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(11.))
                    .line_height(px(18.))
                    .text_color(color)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .font_family(font_body())
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(message_color)
                    .child(self.status.clone()),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn dialog_shell(
        &self,
        key: &'static str,
        eyebrow: &'static str,
        title: &'static str,
        body: String,
        field: Option<gpui::AnyElement>,
        footer_leading: Option<gpui::AnyElement>,
        footer_bottom: Option<gpui::AnyElement>,
        buttons: Vec<gpui::AnyElement>,
        width: f32,
        t: Theme,
    ) -> gpui::AnyElement {
        let panel = div()
            .id(key)
            .role(gpui::Role::AlertDialog)
            .aria_label(title)
            .aria_description(body.clone())
            .w_full()
            .max_w(px(width))
            .border_1()
            .border_color(t.line_strong())
            .bg(rgb(t.bg_raised))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .border_b_1()
                    .border_color(t.line())
                    .child(hud_label(eyebrow, t.muted()))
                    .child(hud_label("qSWITCH · LOCAL", t.faint())),
            )
            .child(
                div()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .font_family(font_display())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(26.))
                            .line_height(px(30.))
                            .text_color(rgb(t.ink_strong))
                            .child(title),
                    )
                    .child(
                        div()
                            .font_family(font_body())
                            .text_size(px(15.))
                            .line_height(px(24.))
                            .text_color(t.muted())
                            .child(body),
                    )
                    .when_some(field, |panel, field| panel.child(field)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_6()
                    .py_4()
                    .border_t_1()
                    .border_color(t.line())
                    .child(if let Some(leading) = footer_leading {
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(leading)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .flex_wrap()
                                    .gap_3()
                                    .children(buttons),
                            )
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .flex_wrap()
                            .gap_3()
                            .children(buttons)
                    })
                    .when_some(footer_bottom, |footer, bottom| {
                        footer.child(div().flex().justify_start().child(bottom))
                    }),
            );
        panel
            .with_animation(
                key,
                Animation::new(Duration::from_millis(160)).with_easing(gpui::ease_in_out),
                |panel, delta| panel.opacity(delta),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn queue_role_square(
        &self,
        id: impl Into<ElementId>,
        role: LeagueRole,
        selected: bool,
        blue_icon: bool,
        accessible_label: String,
        action: UiAction,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let click_action = action.clone();
        let key_action = action;
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(accessible_label)
            .focusable()
            .tab_stop(true)
            .flex()
            .items_center()
            .justify_center()
            .size(px(48.))
            .border_1()
            .border_color(if selected {
                rgb(t.accent_ink)
            } else {
                t.line_strong()
            })
            .bg(rgb(t.bg_sunken))
            .cursor_pointer()
            .hover(move |s| s.border_color(rgb(t.accent_ink)))
            .focus(move |s| s.shadow(focus_ring(t.accent_ink)))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(click_action.clone(), window, cx);
            }))
            .on_key_down(
                cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        view.act(key_action.clone(), window, cx);
                    }
                }),
            )
            .child(
                gpui::img(role_icon(role, blue_icon))
                    .size(px(26.))
                    .object_fit(gpui::ObjectFit::Contain),
            )
            .into_any_element()
    }

    fn queue_role_boxes(
        &self,
        prompt: &QueuePrompt,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let slot_square = |slot: RoleSlot, role: LeagueRole| {
            let (id, caption) = match slot {
                RoleSlot::First => ("role-first", "Primary role"),
                RoleSlot::Second => ("role-second", "Secondary role"),
            };
            self.queue_role_square(
                id,
                role,
                prompt.role_picker == Some(slot),
                false,
                format!("{caption}: {}", role.label()),
                UiAction::ToggleRolePicker(slot),
                t,
                cx,
            )
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(slot_square(RoleSlot::First, prompt.roles.first))
            .child(slot_square(RoleSlot::Second, prompt.roles.second))
            .into_any_element()
    }

    fn queue_role_options(
        &self,
        prompt: &QueuePrompt,
        t: Theme,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let slot = prompt.role_picker?;
        let current = match slot {
            RoleSlot::First => prompt.roles.first,
            RoleSlot::Second => prompt.roles.second,
        };
        let caption = match slot {
            RoleSlot::First => "Primary role",
            RoleSlot::Second => "Secondary role",
        };
        let mut options = div().id("role-options").flex().items_center().gap_2();
        for (index, role) in LeagueRole::ALL.into_iter().enumerate() {
            let selected = role == current;
            options = options.child(self.queue_role_square(
                ("role-option", index),
                role,
                selected,
                selected,
                format!("{caption}: {}", role.label()),
                UiAction::PickRole(slot, role),
                t,
                cx,
            ));
        }
        Some(options.into_any_element())
    }

    fn queue_start_toggle(&self, checked: bool, t: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        div()
            .id("queue-start-toggle")
            .role(gpui::Role::CheckBox)
            .aria_label("Start the queue")
            .aria_toggled(gpui::accesskit::Toggled::from(checked))
            .focusable()
            .tab_stop(true)
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.))
            .py(px(10.))
            .border_1()
            .border_color(t.line())
            .bg(rgb(t.bg_sunken))
            .cursor_pointer()
            .hover(move |s| s.border_color(t.line_strong()))
            .focus(move |s| s.shadow(focus_ring(t.accent_ink)))
            .on_click(cx.listener(|view, _, window, cx| {
                view.act(UiAction::ToggleStartQueue, window, cx);
            }))
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    view.act(UiAction::ToggleStartQueue, window, cx);
                }
            }))
            .child(
                div()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .when(checked, |box_element| {
                        box_element
                            .border_color(rgb(t.invert_bg))
                            .bg(rgb(t.invert_bg))
                            .text_color(rgb(t.invert_fg))
                            .child(icon(Icon::Check, 14.))
                    })
                    .when(!checked, |box_element| {
                        box_element.border_color(t.line_strong()).bg(rgb(t.bg))
                    }),
            )
            .child(
                div()
                    .font_family(font_mono())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(11.))
                    .text_color(rgb(t.ink))
                    .child("START THE QUEUE"),
            )
            .into_any_element()
    }

    fn dialog_panel(&self, t: Theme, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        if let Some((operation, message)) = &self.pending {
            let (title, confirm_label, confirm_icon, destructive) = confirm_meta(operation);
            let confirm_kind = if destructive {
                ButtonKind::Danger
            } else {
                ButtonKind::Primary
            };
            let buttons = vec![
                self.button(
                    "cancel-confirm",
                    "CANCEL",
                    None,
                    ButtonKind::Outline,
                    UiAction::Cancel,
                    true,
                    Some(&self.dialog_cancel_focus),
                    t,
                    cx,
                )
                .into_any_element(),
                self.button(
                    "confirm",
                    confirm_label,
                    Some(confirm_icon),
                    confirm_kind,
                    UiAction::Confirm,
                    true,
                    Some(&self.dialog_primary_focus),
                    t,
                    cx,
                )
                .into_any_element(),
            ];
            return Some(self.dialog_shell(
                "dialog-confirm",
                "02 / CONFIRM",
                title,
                message.clone(),
                None,
                None,
                None,
                buttons,
                480.,
                t,
            ));
        }
        if let Some(prompt) = &self.queue_prompt {
            let body = if prompt.change {
                format!(
                    "Close League and Riot Client and switch to {}? Pick a queue to create its lobby. Check Start the queue to begin matchmaking automatically; accept the ready check yourself.",
                    prompt.name
                )
            } else {
                format!(
                    "Launch League as {} and enter a lobby? Pick a queue to create its lobby. Check Start the queue to begin matchmaking automatically; accept the ready check yourself.",
                    prompt.name
                )
            };
            let mut buttons = Vec::new();
            for (index, queue) in LeagueQueue::ALL.into_iter().enumerate() {
                buttons.push(
                    self.button(
                        ("queue", index),
                        queue.label(),
                        Some(Icon::Play),
                        ButtonKind::League,
                        UiAction::ChooseQueue(queue),
                        true,
                        (index == 0).then_some(&self.dialog_primary_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let mut bottom = div().flex().flex_col().gap_3();
            if let Some(options) = self.queue_role_options(prompt, t, cx) {
                bottom = bottom.child(options);
            }
            let bottom = bottom
                .child(self.queue_start_toggle(prompt.start_queue, t, cx))
                .into_any_element();
            return Some(self.dialog_shell(
                "dialog-queue",
                "02 / LEAGUE QUEUE",
                "Choose a queue",
                body,
                None,
                Some(self.queue_role_boxes(prompt, t, cx)),
                Some(bottom),
                buttons,
                760.,
                t,
            ));
        }
        if let Some(name) = &self.note_edit {
            let mut field = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(hud_label("PROFILE NOTE (OPTIONAL)", t.faint()))
                .child(self.input.clone());
            if let Some(error) = &self.input_error {
                field = field.child(
                    div()
                        .font_family(font_body())
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgb(t.danger))
                        .child(error.clone()),
                );
            }
            let buttons = vec![
                self.button(
                    "cancel-note",
                    "CANCEL",
                    None,
                    ButtonKind::Outline,
                    UiAction::Cancel,
                    true,
                    Some(&self.dialog_cancel_focus),
                    t,
                    cx,
                )
                .into_any_element(),
                self.button(
                    "save-note",
                    "SAVE NOTE",
                    Some(Icon::Check),
                    ButtonKind::Primary,
                    UiAction::SaveNote,
                    true,
                    Some(&self.dialog_primary_focus),
                    t,
                    cx,
                )
                .into_any_element(),
            ];
            return Some(self.dialog_shell(
                "dialog-note",
                "02 / PROFILE NOTE",
                "Edit note",
                format!("Set an optional note for {name}. Leave it empty to remove the note."),
                Some(field.into_any_element()),
                None,
                None,
                buttons,
                480.,
                t,
            ));
        }
        let busy = self.busy;
        match self.add_step {
            AddAccountStep::Closed => None,
            AddAccountStep::Choose => {
                let buttons = vec![
                    self.button(
                        "cancel-add",
                        "CANCEL",
                        None,
                        ButtonKind::Outline,
                        UiAction::Cancel,
                        !busy,
                        Some(&self.dialog_cancel_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                    self.button(
                        "another-account",
                        "LOG INTO ANOTHER ACCOUNT",
                        Some(Icon::ArrowRight),
                        ButtonKind::DangerOutline,
                        UiAction::Prepare,
                        !busy,
                        None,
                        t,
                        cx,
                    )
                    .into_any_element(),
                    self.button(
                        "save-current",
                        "SAVE CURRENT LOGIN",
                        Some(Icon::Check),
                        ButtonKind::Primary,
                        UiAction::SaveCurrent,
                        !busy,
                        Some(&self.dialog_primary_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                ];
                Some(self.dialog_shell(
                    "dialog-choose",
                    "02 / ADD ACCOUNT",
                    "Add account",
                    "Already signed into the account you want? Save the current login. Otherwise, sign into another account through Riot Client.".into(),
                    None,
                    None,
                    None,
                    buttons,
                    480.,
                    t,
                ))
            }
            AddAccountStep::SignIn => {
                let buttons = vec![
                    self.button(
                        "cancel-add",
                        "CANCEL",
                        None,
                        ButtonKind::Outline,
                        UiAction::Cancel,
                        !busy,
                        Some(&self.dialog_cancel_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                    self.button(
                        "signed-in",
                        "I'VE SIGNED IN",
                        Some(Icon::Check),
                        ButtonKind::Primary,
                        UiAction::SignedIn,
                        !busy,
                        Some(&self.dialog_primary_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                ];
                Some(self.dialog_shell(
                    "dialog-signin",
                    "02 / ADD ACCOUNT · SIGN IN",
                    "Sign into Riot Client",
                    "In the Riot Client window, log into your next account with Stay signed in checked. Then return here. Your saved accounts stay intact; do not click Sign Out.".into(),
                    None,
                    None,
                    None,
                    buttons,
                    480.,
                    t,
                ))
            }
            AddAccountStep::Name => {
                let field = if busy {
                    hud_label("SAVING ACCOUNT…", rgb(t.accent_ink)).into_any_element()
                } else {
                    let mut field = div().flex().flex_col().gap_2();
                    field = field.child(hud_label("RIOT ID", t.faint()));
                    if let Some(name) = &self.resolved_name {
                        let (game, tag) = riot_id_parts(name);
                        let mut id_line = div().flex().items_baseline().gap_1().child(
                            div()
                                .font_family(font_display())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_size(px(22.))
                                .line_height(px(26.))
                                .text_color(rgb(t.ink))
                                .child(game.to_owned()),
                        );
                        if let Some(tag) = tag {
                            id_line = id_line.child(
                                div()
                                    .font_family(font_display())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(22.))
                                    .line_height(px(26.))
                                    .text_color(t.muted())
                                    .child(format!("#{tag}")),
                            );
                        }
                        field = field.child(id_line);
                    }
                    field = field
                        .child(
                            div()
                                .pt_1()
                                .child(hud_label("PROFILE NOTE (OPTIONAL)", t.faint())),
                        )
                        .child(self.input.clone());
                    if let Some(error) = &self.input_error {
                        field = field.child(
                            div()
                                .font_family(font_body())
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(rgb(t.danger))
                                .child(error.clone()),
                        );
                    }
                    field.into_any_element()
                };
                let buttons = vec![
                    self.button(
                        "cancel-add",
                        "CANCEL",
                        None,
                        ButtonKind::Outline,
                        UiAction::Cancel,
                        !busy,
                        Some(&self.dialog_cancel_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                    self.button(
                        "save",
                        "SAVE ACCOUNT",
                        Some(Icon::Check),
                        ButtonKind::Primary,
                        UiAction::Save,
                        !busy,
                        Some(&self.dialog_primary_focus),
                        t,
                        cx,
                    )
                    .into_any_element(),
                ];
                Some(self.dialog_shell(
                    "dialog-name",
                    "02 / ADD ACCOUNT · NOTE",
                    "Save account",
                    "The Riot ID is detected automatically. Add an optional note that appears next to it. Stay signed in must be checked; saving closes Riot Client and captures the current login.".into(),
                    Some(field),
                    None,
                    None,
                    buttons,
                    480.,
                    t,
                ))
            }
        }
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme(window);
        let available = !self.busy
            && self.pending.is_none()
            && self.note_edit.is_none()
            && self.queue_prompt.is_none()
            && self.add_step == AddAccountStep::Closed
            && self.store.is_some();
        let update_actions = !self.busy
            && self.pending.is_none()
            && self.note_edit.is_none()
            && self.queue_prompt.is_none()
            && self.add_step == AddAccountStep::Closed;
        let update_banner = self
            .update
            .as_ref()
            .map(|update| self.update_banner(update, update_actions, t, cx));
        let frame = div()
            .id("frame")
            .relative()
            .w_full()
            .max_w(px(1280.))
            .h_full()
            .flex()
            .flex_col()
            .border_x_1()
            .border_color(t.line())
            .child(corner_tick(true, t.line_strong()))
            .child(corner_tick(false, t.line_strong()))
            .child(
                div()
                    .h(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(40.))
                    .border_b_1()
                    .border_color(t.line())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(hud_label("01", t.faint()))
                            .child(hud_label("/", t.faint()))
                            .child(hud_label("PROFILES", t.muted())),
                    )
                    .child(hud_label(
                        format!(
                            "{:02} SAVED · v{}",
                            self.profiles.len(),
                            env!("CARGO_PKG_VERSION")
                        ),
                        t.faint(),
                    )),
            )
            .when_some(update_banner, |frame, banner| frame.child(banner))
            .child(
                div()
                    .px(px(40.))
                    .pt(px(32.))
                    .pb(px(24.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .text_color(rgb(t.ink_strong))
                            .child(
                                div()
                                    .font_family(font_display())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(38.))
                                    .line_height(px(42.))
                                    .child("Profiles. One "),
                            )
                            .child(
                                div()
                                    .font_family(font_editorial())
                                    .italic()
                                    .font_weight(gpui::FontWeight::NORMAL)
                                    .text_size(px(46.))
                                    .line_height(px(46.))
                                    .child("switch"),
                            )
                            .child(
                                div()
                                    .font_family(font_display())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(38.))
                                    .line_height(px(42.))
                                    .child("."),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(6.))
                            .font_family(font_body())
                            .text_size(px(16.))
                            .line_height(px(25.))
                            .text_color(t.muted())
                            .child("Launch League or Valorant under a saved Riot account. Sessions stay on this PC."),
                    )
                    .child(
                        div()
                            .mt(px(20.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .child(self.button(
                                "add",
                                "ADD ACCOUNT",
                                Some(Icon::Plus),
                                ButtonKind::Primary,
                                UiAction::Add,
                                available,
                                None,
                                t,
                                cx,
                            )),
                    ),
            )
            .child(self.profile_list(available, t, cx));

        let mut main = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .justify_center()
            .when_some(self.particles.clone(), |main, particles| {
                main.child(particles)
            })
            .child(frame);
        if let Some(dialog) = self.dialog_panel(t, cx) {
            main = main.child(
                div()
                    .id("dialog-scrim")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(0x000000).opacity(if t.dark { 0.55 } else { 0.32 }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _, window, cx| {
                            if view.pending.is_some()
                                || view.note_edit.is_some()
                                || view.queue_prompt.is_some()
                                || view.add_step != AddAccountStep::Closed
                            {
                                view.act(UiAction::Cancel, window, cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(dialog),
                    ),
            );
        }

        div()
            .id("qswitch")
            .role(gpui::Role::Application)
            .aria_label("qSwitch")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &NextControl, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousControl, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|view, _: &CancelDialog, window, cx| {
                if view.pending.is_some()
                    || view.note_edit.is_some()
                    || view.queue_prompt.is_some()
                    || view.add_step != AddAccountStep::Closed
                {
                    view.act(UiAction::Cancel, window, cx);
                }
            }))
            .on_mouse_move(
                cx.listener(|view, event: &gpui::MouseMoveEvent, _window, cx| {
                    if let Some(particles) = &view.particles {
                        particles.update(cx, |field, _| field.set_mouse(Some(event.position)));
                    }
                }),
            )
            .on_mouse_exit(cx.listener(|view, _: &gpui::MouseExitEvent, _window, cx| {
                if let Some(particles) = &view.particles {
                    particles.update(cx, |field, _| field.set_mouse(None));
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.bg))
            .text_color(rgb(t.ink))
            .font_family(font_body())
            .text_size(px(15.))
            .child(self.titlebar(window, t, cx))
            .child(main)
            .child(self.status_bar(t))
            .when(cfg!(debug_assertions), |root| {
                let location = crate::devlog::path()
                    .map(|path| format!("DEV LOG / {}", path.display()))
                    .unwrap_or_else(|| {
                        "DEV LOG / unavailable; see the console for the logging error.".into()
                    });
                root.child(
                    div()
                        .id("dev-log")
                        .role(gpui::Role::Paragraph)
                        .aria_label(location.clone())
                        .px(px(40.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(t.line())
                        .font_family(font_mono())
                        .text_size(px(10.))
                        .text_color(t.faint())
                        .truncate()
                        .child(location),
                )
            })
    }
}

pub fn open(cx: &mut App) {
    register_fonts(cx);
    cx.bind_keys([
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
        KeyBinding::new("escape", CancelDialog, None),
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
    ]);
    cx.on_window_closed(|cx, _| {
        log::info!("ui.window.closed remaining={}", cx.windows().len());
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    let bounds = Bounds::centered(None, size(px(1040.), px(760.)), cx);
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.), px(640.))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("qSwitch".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Switcher::new(window, cx)),
    );
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            riot::show_error(&format!("Could not open qSwitch: {error}"));
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
    cx.activate(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resetting_waits_for_manual_sign_in() {
        let step = AddAccountStep::Choose;
        assert_eq!(step.after_operation(&Operation::Prepare, false), step);
        let step = step.after_operation(&Operation::Prepare, true);
        assert_eq!(step, AddAccountStep::SignIn);
        let save = Operation::Save {
            name: "Account B".into(),
            note: String::new(),
            overwrite: false,
        };
        assert_eq!(step.after_operation(&save, true), AddAccountStep::SignIn);
    }

    #[test]
    fn failed_save_keeps_the_name_step_open_for_retry() {
        for overwrite in [false, true] {
            let save = Operation::Save {
                name: "Main".into(),
                note: "Smurf".into(),
                overwrite,
            };
            let step = AddAccountStep::Name;
            assert_eq!(step.after_operation(&save, false), step);
            assert_eq!(step.after_operation(&save, true), AddAccountStep::Closed);
        }
    }

    #[test]
    fn confirmation_buttons_name_the_action() {
        let (title, label, icon, destructive) = confirm_meta(&Operation::Delete("A".into()));
        assert_eq!(title, "Delete saved profile");
        assert_eq!(label, "DELETE PROFILE");
        assert_eq!(icon, Icon::Trash);
        assert!(destructive);

        let (_, label, icon, destructive) = confirm_meta(&Operation::Prepare);
        assert_eq!(label, "PREPARE NEW ACCOUNT");
        assert_eq!(icon, Icon::ArrowRight);
        assert!(destructive);

        let (title, label, _, destructive) = confirm_meta(&Operation::Save {
            name: "A".into(),
            note: String::new(),
            overwrite: true,
        });
        assert_eq!(title, "Overwrite saved account");
        assert_eq!(label, "OVERWRITE ACCOUNT");
        assert!(destructive);
    }

    #[test]
    fn league_role_icons_decode() {
        for role in LeagueRole::ALL {
            for blue in [false, true] {
                let size = role_icon(role, blue).size(0);
                assert_eq!(size.width.0, 136);
                assert_eq!(size.height.0, 136);
            }
        }
    }

    #[test]
    fn active_product_buttons_offer_account_switch() {
        let active = Some(("A", Product::League));
        let (action, label, icon, change) = launch_button(active, "B", Product::League);
        assert_eq!(label, "CHANGE ACCOUNT");
        assert_eq!(icon, Icon::Refresh);
        assert!(change);
        assert!(matches!(
            action,
            UiAction::ChangeAccount(name, Product::League) if name == "B"
        ));

        let (action, label, _, change) = launch_button(active, "A", Product::League);
        assert_eq!(label, "LAUNCH LEAGUE");
        assert!(!change);
        assert!(matches!(
            action,
            UiAction::Launch(name, Product::League) if name == "A"
        ));

        let (action, label, _, change) = launch_button(active, "B", Product::Valorant);
        assert_eq!(label, "LAUNCH VALORANT");
        assert!(!change);
        assert!(matches!(
            action,
            UiAction::Launch(name, Product::Valorant) if name == "B"
        ));
        assert!(!launch_button(None, "B", Product::League).3);
    }
}
