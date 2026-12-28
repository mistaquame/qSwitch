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
    time::{Duration, Instant},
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
    chat, particles,
    profiles::{Favourite, Store, validate_note},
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
    ChooseQueue(Option<LeagueQueue>),
    ToggleRolePicker(RoleSlot),
    PickRole(RoleSlot, LeagueRole),
    ToggleStartQueue,
    EditNote(String),
    SaveNote,
    OpenFavourites,
    AddFavourite(String),
    RemoveFavourite(String),
    JoinFavourite(String),
    ToggleTheme,
    ToggleAppearOffline,
    Confirm,
    Cancel,
    OpenUpdate,
    DismissUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoleSlot {
    First,
    Second,
}

const ROLE_PICKER_DURATION: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
enum RolePickerTarget {
    Open,
    Closed,
    DismissDialog,
}

#[derive(Clone, Copy)]
struct RolePicker {
    slot: RoleSlot,
    target: RolePickerTarget,
    started: Instant,
    from: f32,
}

impl RolePicker {
    fn animated_progress(self, now: Instant, reduce_motion: bool) -> Option<f32> {
        (!reduce_motion && now.duration_since(self.started) < ROLE_PICKER_DURATION)
            .then(|| self.progress(now))
    }

    fn progress(self, now: Instant) -> f32 {
        let time = (now.duration_since(self.started).as_secs_f32()
            / ROLE_PICKER_DURATION.as_secs_f32())
        .min(1.);
        if self.target == RolePickerTarget::Open {
            self.from + (1. - self.from) * (1. - (1. - time).powi(3))
        } else {
            self.from * (1. - time.powi(3))
        }
    }

    fn retarget(&mut self, target: RolePickerTarget, now: Instant) {
        if self.target == RolePickerTarget::Open || target == RolePickerTarget::Open {
            self.from = self.progress(now);
            self.started = now;
        }
        self.target = target;
    }
}

#[derive(Clone)]
struct QueuePrompt {
    name: String,
    change: bool,
    level: Option<u32>,
    start_queue: bool,
    roles: LeagueRoles,
    role_picker: Option<RolePicker>,
}

impl QueuePrompt {
    fn launch(&self, queue: Option<LeagueQueue>) -> Operation {
        Operation::Launch {
            name: self.name.clone(),
            product: Product::League,
            queue,
            roles: self.roles,
            start_queue: queue.is_some() && self.start_queue,
            join: None,
        }
    }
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
    Tft,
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

const ON_HUE: u32 = 0x000000;
// League logo blue, Teamfight Tactics yellow, and VALORANT logo red.
const LEAGUE_BLUE: u32 = 0x2ea5fa;
const TFT_YELLOW: u32 = 0xdac604;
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
    favourites_particles: u32,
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
                favourites_particles: 0xf26b1d,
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
                favourites_particles: 0xf26b1d,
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

const PRESENCE_ONLINE: u32 = 0x3fbf6f;

fn presence_dot(online: Option<bool>, t: Theme) -> gpui::Div {
    let color = match online {
        Some(true) => rgb(PRESENCE_ONLINE),
        Some(false) => t.faint(),
        None => t.line_strong(),
    };
    div().size(px(8.)).flex_shrink_0().rounded_full().bg(color)
}

fn hud_label(text: impl Into<String>, color: gpui::Rgba) -> gpui::Div {
    div()
        .font_family(font_mono())
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_size(px(11.))
        .text_color(color)
        .child(text.into())
}

fn decode_friend_icon(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    let mut data = reader.decode().ok()?.into_rgba8();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(data)])))
}

fn decode_role_icon(bytes: &[u8]) -> Arc<RenderImage> {
    let mut data = image::load_from_memory(bytes)
        .expect("embedded role icon should decode")
        .into_rgba8();
    // Role icons are colorless: desaturate to Rec. 601 luma, then swap to GPUI's BGRA.
    for pixel in data.as_chunks_mut::<4>().0 {
        let luma = (0.299 * f32::from(pixel[0])
            + 0.587 * f32::from(pixel[1])
            + 0.114 * f32::from(pixel[2]))
        .round() as u8;
        pixel[0] = luma;
        pixel[1] = luma;
        pixel[2] = luma;
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}

fn role_icon(role: LeagueRole) -> Arc<RenderImage> {
    static ICONS: OnceLock<[Arc<RenderImage>; 6]> = OnceLock::new();
    let icons = ICONS.get_or_init(|| {
        [
            decode_role_icon(include_bytes!("role-icons/top.png")),
            decode_role_icon(include_bytes!("role-icons/jungle.png")),
            decode_role_icon(include_bytes!("role-icons/middle.png")),
            decode_role_icon(include_bytes!("role-icons/bottom.png")),
            decode_role_icon(include_bytes!("role-icons/utility.png")),
            decode_role_icon(include_bytes!("role-icons/fill.png")),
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
    icons[index].clone()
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
            Product::League => ("LEAGUE", Icon::Play),
            Product::Tft => ("TFT", Icon::Play),
            Product::Valorant => ("VALORANT", Icon::Play),
        };
        (
            UiAction::Launch(name.to_owned(), product),
            label,
            icon,
            false,
        )
    }
}

fn close_warning_text(product: Option<Product>) -> &'static str {
    match product {
        Some(Product::League) => "League is running. Close League first.",
        Some(Product::Tft) => "TFT is running. Close TFT first.",
        Some(Product::Valorant) => "Valorant is running. Close Valorant first.",
        None => "qSwitch is still working. Wait for it to finish before closing.",
    }
}

fn favourite_uses_active_account(favourite: &Favourite, active: Option<&str>) -> bool {
    active.is_some_and(|active| {
        favourite
            .profile
            .as_deref()
            .is_none_or(|source| source.eq_ignore_ascii_case(active))
    })
}

fn favourite_presence(
    favourite: &Favourite,
    active: Option<&str>,
    chat_profile: Option<&str>,
    roster: &chat::Roster,
) -> Option<bool> {
    if !favourite_uses_active_account(favourite, active)
        || !active
            .zip(chat_profile)
            .is_some_and(|(active, chat)| active.eq_ignore_ascii_case(chat))
        || roster.status != Some(chat::Status::Ready)
    {
        return None;
    }
    let mut matches = roster
        .friends
        .iter()
        .filter(|friend| friend.name.eq_ignore_ascii_case(&favourite.name));
    let friend = matches.next()?;
    matches.next().is_none().then_some(friend.online)
}

fn favourite_presence_or_retained(
    favourite: &Favourite,
    active: Option<&str>,
    chat_profile: Option<&str>,
    roster: &chat::Roster,
    retained: Option<(&str, &chat::Roster)>,
) -> Option<bool> {
    favourite_presence(favourite, active, chat_profile, roster).or_else(|| {
        let (profile, roster) = retained?;
        favourite_presence(favourite, active, Some(profile), roster)
    })
}

fn favourite_join(
    favourite: &Favourite,
    roster: &chat::Roster,
    chat_profile: Option<&str>,
    profiles: &[String],
) -> Option<(String, riot::LeagueJoin, &'static str)> {
    if roster.status != Some(chat::Status::Ready) {
        return None;
    }
    let source = favourite.profile.as_deref().or(chat_profile)?;
    let profile = profiles
        .iter()
        .find(|name| name.eq_ignore_ascii_case(source))?;
    let mut matches = roster
        .friends
        .iter()
        .filter(|friend| friend.name.eq_ignore_ascii_case(&favourite.name));
    let friend = matches.next()?;
    // Legacy favourites store only a display name; never guess between duplicate Riot IDs.
    if matches.next().is_some() || !friend.online {
        return None;
    }
    let party = friend.league_party.as_ref()?;
    Some((
        profile.clone(),
        riot::LeagueJoin {
            friend: friend.name.clone(),
            puuid: friend.puuid.clone(),
            party_id: party.id.clone(),
        },
        party.label,
    ))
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
    active_profile: Option<String>,
    avatars: HashMap<String, Arc<Path>>,
    friend_icons: HashMap<(String, String), u32>,
    icon_images: HashMap<u32, Option<Arc<RenderImage>>>,
    levels: HashMap<String, u32>,
    ranks: HashMap<String, String>,
    notes: HashMap<String, String>,
    particles: Option<Entity<particles::ParticleField>>,
    favourite_particles: Option<Entity<particles::ParticleField>>,
    input: Entity<TextInput>,
    input_error: Option<String>,
    add_step: AddAccountStep,
    resolved_name: Option<String>,
    note_edit: Option<String>,
    favourites: Vec<Favourite>,
    favourites_open: bool,
    chat: Option<chat::Session>,
    chat_profile: Option<String>,
    chat_offline: bool,
    chat_generation: u64,
    friend_filter: Entity<TextInput>,
    roster: chat::Roster,
    retained_roster: Option<(String, chat::Roster)>,
    queue_prompt: Option<QueuePrompt>,
    pending: Option<(Operation, String)>,
    update: Option<AvailableUpdate>,
    updating: bool,
    busy: bool,
    close_warning: bool,
    active_launch: Option<(String, Product)>,
    launching: bool,
    last_played: HashMap<String, u64>,
    initial_shortcut: Option<(String, Product)>,
    launch_stop: Option<Arc<AtomicBool>>,
    next_launch: Option<Operation>,
    dark_mode: Option<bool>,
    appear_offline: bool,
    status: String,
    error: bool,
}

impl Switcher {
    fn poll_shortcuts(&self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |entity, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if entity
                    .update_in(cx, |view, window, cx| {
                        if let Some(request) = crate::desktop::take_shortcut() {
                            crate::desktop::restore(window);
                            view.launch_shortcut(
                                &request.name,
                                request.product,
                                request.from_tray,
                                cx,
                            );
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn launch_shortcut(
        &mut self,
        name: &str,
        product: Product,
        from_tray: bool,
        cx: &mut Context<Self>,
    ) {
        let switch = self
            .active_launch
            .as_ref()
            .filter(|current| {
                from_tray
                    && !self.launching
                    && self.next_launch.is_none()
                    && !crate::desktop::same_launch(current, name, product)
            })
            .map(|(_, game)| *game);
        if self.updating
            || self.store.is_none()
            || !self.launch_dialogs_closed()
            || (!self.update_actions_enabled() && switch.is_none())
        {
            self.status =
                "Finish the current activity before launching from the tray or a desktop shortcut."
                    .into();
            self.error = true;
        } else if let Some(name) = self
            .profiles
            .iter()
            .find(|saved| saved.eq_ignore_ascii_case(name))
            .cloned()
        {
            let operation = Operation::Launch {
                name: name.clone(),
                product,
                queue: None,
                roles: LeagueRoles::default(),
                start_queue: false,
                join: None,
            };
            if let Some(game) = switch {
                if let Some(stop) = &self.launch_stop {
                    self.next_launch = Some(operation);
                    stop.store(true, Ordering::Relaxed);
                    self.error = false;
                    self.status = format!(
                        "Closing {} and Riot Client to launch {} as {name}…",
                        game.label(),
                        product.label()
                    );
                }
            } else {
                self.run(Some(operation), cx);
            }
        } else {
            self.status = "The saved account for this launch is missing.".into();
            self.error = true;
        }
        cx.notify();
    }

    fn create_shortcut(&mut self, name: String, product: Product, cx: &mut Context<Self>) {
        if !self.update_actions_enabled() {
            return;
        }
        let task = cx
            .background_executor()
            .spawn(async move { crate::desktop::create_shortcut(&name, product) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |view, cx| {
                if !view.busy {
                    (view.status, view.error) = match result {
                        Ok(_) => (
                            format!("Created a {} shortcut on your desktop.", product.label()),
                            false,
                        ),
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (
                            "A shortcut with this name already exists on your desktop.".into(),
                            true,
                        ),
                        Err(error) => (
                            format!("Could not create the desktop shortcut. {error}"),
                            true,
                        ),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn theme(&self, window: &Window) -> Theme {
        let theme = self
            .dark_mode
            .map(Theme::from_appearance)
            .unwrap_or_else(|| Theme::from_window(window));
        crate::desktop::set_theme(theme.dark);
        theme
    }

    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        initial_shortcut: Option<(String, Product)>,
    ) -> Self {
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
        let friend_filter = cx.new(|cx| TextInput {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: "".into(),
            placeholder: "Filter friends".into(),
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
        let dark_mode = match store.as_ref().map(Store::dark_mode) {
            Some(Ok(dark_mode)) => dark_mode,
            Some(Err(error)) => {
                log::warn!("theme.setting.invalid error={error}");
                None
            }
            None => None,
        };
        for field in [&input, &friend_filter] {
            field.update(cx, |input, _| {
                input.theme = dark_mode.map(Theme::from_appearance);
            });
        }
        let appear_offline = match store.as_ref().map(Store::appear_offline) {
            Some(Ok(enabled)) => enabled,
            Some(Err(error)) => {
                log::warn!("appear_offline.setting.invalid error={error}");
                false
            }
            None => false,
        };
        let active_profile = match store.as_ref().map(Store::active_profile) {
            Some(Ok(profile)) => profile,
            Some(Err(error)) => {
                log::warn!("active_profile.setting.invalid error={error}");
                None
            }
            None => None,
        };
        let favourites = match store.as_ref().map(Store::favourites) {
            Some(Ok(names)) => names,
            Some(Err(error)) => {
                log::warn!("favourites.load.failed error={error}");
                Vec::new()
            }
            None => Vec::new(),
        };
        let mut view = Self {
            focus,
            dialog_cancel_focus,
            dialog_primary_focus,
            store,
            profiles: vec![],
            active_profile,
            avatars: HashMap::new(),
            friend_icons: HashMap::new(),
            icon_images: HashMap::new(),
            levels: HashMap::new(),
            ranks: HashMap::new(),
            notes: HashMap::new(),
            particles: (particles::ENABLED && !cx.reduce_motion())
                .then(|| cx.new(|_| particles::ParticleField::new())),
            favourite_particles: (particles::ENABLED && !cx.reduce_motion()).then(|| {
                cx.new(|_| {
                    particles::ParticleField::new()
                        .with_color_and_count(Theme::from_window(window).favourites_particles, 24)
                })
            }),
            input,
            input_error: None,
            add_step: AddAccountStep::Closed,
            resolved_name: None,
            note_edit: None,
            favourites,
            favourites_open: false,
            chat: None,
            chat_profile: None,
            chat_offline: false,
            chat_generation: 0,
            friend_filter,
            roster: chat::Roster::default(),
            retained_roster: None,
            queue_prompt: None,
            pending: None,
            update: None,
            updating: false,
            busy: false,
            close_warning: false,
            active_launch: None,
            launching: false,
            last_played: HashMap::new(),
            initial_shortcut,
            launch_stop: None,
            next_launch: None,
            dark_mode,
            appear_offline,
            status,
            error,
        };
        cx.observe(&view.input, |view, _, cx| {
            if view.input_error.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&view.friend_filter, |_, _, cx| cx.notify())
            .detach();
        crate::desktop::attach(window);
        view.poll_shortcuts(window, cx);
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
            self.close_warning = true;
            self.status = if self.updating {
                "Keep qSwitch open until the update finishes."
            } else {
                "Keep qSwitch open until the operation and session backup finish. Close the game first if it is running."
            }.into();
            cx.notify();
            false
        } else {
            true
        }
    }

    /// Starts, restarts or drops the read-only chat session to match the active
    /// profile, the offline switch and whether any Riot process is running.
    fn stop_chat(&mut self) {
        self.chat = None;
        self.chat_profile = None;
        self.chat_generation = self.chat_generation.wrapping_add(1);
    }

    fn sync_chat(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            self.stop_chat();
            self.roster = chat::Roster::default();
            return;
        };
        let profile = self.active_profile.clone().filter(|_| !self.busy);
        let allowed = profile.is_some() && !riot::any_riot_process_running();
        if !allowed
            || self.chat_profile != profile
            || self.roster.status == Some(chat::Status::Failed)
            || (self.chat.is_some() && self.chat_offline != self.appear_offline)
        {
            self.stop_chat();
            self.roster = chat::Roster::default();
        }
        let Some(name) = profile.filter(|_| allowed) else {
            return;
        };
        if self.chat.is_some() {
            return;
        }
        let Ok(path) = store.profile(&name) else {
            return;
        };
        log::info!(
            "chat.session.start profile={name:?} offline={}",
            self.appear_offline
        );
        self.chat = Some(chat::Session::start(&path, self.appear_offline));
        self.chat_profile = Some(name);
        self.chat_offline = self.appear_offline;
        self.chat_generation = self.chat_generation.wrapping_add(1);
        self.schedule_roster_poll(cx);
    }

    fn schedule_roster_poll(&self, cx: &mut Context<Self>) {
        let generation = self.chat_generation;
        let task = cx
            .background_executor()
            .spawn(async { std::thread::sleep(Duration::from_millis(500)) });
        cx.spawn(async move |entity, cx| {
            task.await;
            let _ = entity.update(cx, |view, cx| view.poll_roster(generation, cx));
        })
        .detach();
    }

    /// Copies the session's roster in and keeps polling while the session lives.
    fn poll_roster(&mut self, generation: u64, cx: &mut Context<Self>) {
        if generation != self.chat_generation || self.chat.is_none() {
            return;
        }
        let Some(session) = &self.chat else {
            return;
        };
        let roster = session.roster();
        let changed = roster.status != self.roster.status || roster.friends != self.roster.friends;
        if changed {
            self.roster = roster;
            if matches!(
                self.roster.status,
                Some(chat::Status::Ready | chat::Status::Failed)
            ) {
                self.retained_roster = None;
            }
            self.load_friend_icons(cx);
            if self.favourites_open {
                self.status = self.friend_status();
            }
            cx.notify();
        }
        if self.roster.status != Some(chat::Status::Failed) {
            self.schedule_roster_poll(cx);
        }
    }

    fn load_friend_icons(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.chat_profile.as_deref() else {
            return;
        };
        let mut missing = Vec::new();
        for friend in &self.roster.friends {
            if !self.favourites.iter().any(|favourite| {
                favourite.name.eq_ignore_ascii_case(&friend.name)
                    && favourite
                        .profile
                        .as_deref()
                        .is_none_or(|source| source.eq_ignore_ascii_case(profile))
            }) {
                continue;
            }
            if self
                .roster
                .friends
                .iter()
                .filter(|other| other.name.eq_ignore_ascii_case(&friend.name))
                .count()
                != 1
            {
                continue;
            }
            let Some(id) = friend.icon_id else {
                continue;
            };
            let previous = self
                .friend_icons
                .insert((profile.to_lowercase(), friend.name.to_lowercase()), id);
            if previous != Some(id) || !self.icon_images.contains_key(&id) {
                missing.push(id);
            }
        }
        if !missing.is_empty() {
            self.load_icon_images(missing, cx);
        }
    }

    fn load_icon_images(&mut self, mut missing: Vec<u32>, cx: &mut Context<Self>) {
        missing.retain(|id| {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.icon_images.entry(*id) {
                entry.insert(None);
                true
            } else {
                false
            }
        });
        if missing.is_empty() {
            self.save_friend_icon_mappings(cx);
            return;
        }
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let mut cache_error = None;
            let images = missing
                .into_iter()
                .map(|id| {
                    let cached = store
                        .as_ref()
                        .and_then(|store| store.cached_icon(id).ok().flatten());
                    let bytes = cached.or_else(|| {
                        let bytes = riot::download_icon(id).ok()?;
                        if let Some(store) = &store
                            && let Err(error) = store.cache_icon(id, &bytes)
                        {
                            cache_error = Some(error.to_string());
                        }
                        Some(bytes)
                    });
                    (id, bytes.as_deref().and_then(decode_friend_icon))
                })
                .collect::<Vec<_>>();
            (images, cache_error)
        });
        cx.spawn(async move |entity, cx| {
            let (images, cache_error) = task.await;
            let _ = entity.update(cx, |view, cx| {
                for (id, image) in images {
                    if image.is_some() {
                        view.icon_images.insert(id, image);
                    } else {
                        view.icon_images.remove(&id);
                    }
                }
                if let Some(error) = cache_error {
                    view.error = true;
                    view.status = format!("Could not cache favourite icon images: {error}");
                }
                view.save_friend_icon_mappings(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn save_friend_icon_mappings(&self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let icons = self
            .friend_icons
            .iter()
            .filter(|(_, id)| {
                self.icon_images
                    .get(id)
                    .is_some_and(|image| image.is_some())
            })
            .map(|(key, id)| (key.clone(), *id))
            .collect::<HashMap<_, _>>();
        if icons.is_empty() {
            return;
        }
        let task = cx
            .background_executor()
            .spawn(async move { store.cache_friend_icons(&icons) });
        cx.spawn(async move |entity, cx| {
            if let Err(error) = task.await {
                log::warn!("friends.icon_cache.save.failed error={error}");
                let _ = entity.update(cx, |view, cx| {
                    view.error = true;
                    view.status = format!("Could not cache favourite icon mappings: {error}");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn friend_status(&self) -> String {
        if self.active_profile.is_none() {
            return "Select a profile first; friends come from the active account.".into();
        }
        if self.chat.is_none() {
            return "Friends are unavailable while a Riot game or client is running.".into();
        }
        match self.roster.status {
            Some(chat::Status::Connecting) => "Connecting to Riot chat…".into(),
            Some(chat::Status::Failed) => {
                "Friends unavailable. The saved login may have expired; sign in through Riot Client again.".into()
            }
            _ => {
                let online = self
                    .roster
                    .friends
                    .iter()
                    .filter(|friend| friend.online)
                    .count();
                format!(
                    "{} friends · {online} online.",
                    self.roster.friends.len()
                )
            }
        }
    }

    /// Writes the favourite list and reports the result in the shared status line.
    fn store_favourites(
        &mut self,
        favourites: Vec<Favourite>,
        name: &str,
        added: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.save_favourites(&favourites) {
            Ok(()) => {
                self.favourites = favourites;
                self.load_friend_icons(cx);
                log::info!(
                    "favourites.{} name={name:?}",
                    if added { "add" } else { "remove" }
                );
                self.error = false;
                self.status = if added {
                    format!("{name} added to favourites.")
                } else {
                    format!("{name} removed from favourites.")
                };
            }
            Err(error) => {
                log::error!("favourites.save.failed error={error}");
                self.error = true;
                self.status = format!("Could not save favourites: {error}");
            }
        }
        cx.notify();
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

    fn update_actions_enabled(&self) -> bool {
        !self.busy && self.active_launch.is_none() && self.launch_dialogs_closed()
    }

    fn launch_dialogs_closed(&self) -> bool {
        self.pending.is_none()
            && self.note_edit.is_none()
            && self.queue_prompt.is_none()
            && !self.favourites_open
            && self.add_step == AddAccountStep::Closed
    }

    fn open_update(&mut self, cx: &mut Context<Self>) {
        let Some(update) = self.update.clone() else {
            return;
        };
        if !update.can_install() {
            (self.status, self.error) = match riot::open_url(&update.url) {
                Ok(()) => (
                    format!("Opened the release page for {}.", update.version),
                    false,
                ),
                Err(error) => (format!("Could not open the release page: {error}"), true),
            };
            return;
        }

        self.busy = true;
        self.updating = true;
        self.error = false;
        self.status = format!(
            "Downloading qSwitch {}. The app will restart after updating.",
            update.version
        );
        self.stop_chat();
        let task = cx
            .background_executor()
            .spawn(async move { riot::install_update(&update) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |view, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    log::error!("update.install.failed error={error}");
                    view.updating = false;
                    view.busy = false;
                    view.error = true;
                    view.close_warning = false;
                    view.status = format!("Could not update qSwitch: {error}");
                    view.sync_chat(cx);
                    cx.notify();
                }
            });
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
            WindowControl::Minimize => crate::desktop::minimize(window),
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
        self.retained_roster = match &operation {
            Some(Operation::Launch { name, .. })
                if self.roster.status == Some(chat::Status::Ready)
                    && self
                        .chat_profile
                        .as_deref()
                        .is_some_and(|profile| profile.eq_ignore_ascii_case(name)) =>
            {
                self.chat_profile
                    .clone()
                    .map(|profile| (profile, self.roster.clone()))
            }
            _ => None,
        };
        self.stop_chat();
        self.roster = chat::Roster::default();
        log::debug!(
            "ui.work.begin operation={} add_step={:?}",
            operation.is_some(),
            self.add_step
        );
        self.error = false;
        self.status = match &operation {
            Some(Operation::Launch {
                name,
                join: Some(target),
                ..
            }) => format!(
                "Launching League as {name} to join {}'s lobby when the client is ready. Keep qSwitch open for backup.",
                target.friend
            ),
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
                "Resuming tracking {} as {name} after an earlier close. Keep qSwitch open until the game exits, then the profile is backed up.{}",
                product.label(),
                if self.appear_offline {
                    " Appear as offline is on, but this game was not started through qSwitch's proxy, so it cannot be hidden now."
                } else {
                    ""
                }
            ),
            Some(_) => "Working… Closing Riot processes and updating local session data.".into(),
            None => "Loading profiles…".into(),
        };
        let mut friend_icons = match &operation {
            Some(
                Operation::Launch {
                    name,
                    product: Product::League,
                    ..
                }
                | Operation::Resume {
                    name,
                    product: Product::League,
                },
            ) => self
                .favourites
                .iter()
                .filter(|favourite| favourite_uses_active_account(favourite, Some(name)))
                .filter(|favourite| {
                    self.friend_icons
                        .get(&(name.to_lowercase(), favourite.name.to_lowercase()))
                        .and_then(|id| self.icon_images.get(id))
                        .and_then(|image| image.as_ref())
                        .is_none()
                })
                .map(|favourite| riot::FriendIcon {
                    name: favourite.name.clone(),
                    icon: None,
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        self.launching = matches!(&operation, Some(Operation::Launch { .. }));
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
        crate::desktop::set_minimize_to_tray(self.active_launch.is_some());
        crate::desktop::set_tracked_game(self.active_launch.clone());
        if matches!(&operation, Some(Operation::Resume { .. })) {
            crate::desktop::hide_to_tray();
        }
        let detect_resume = operation.is_none();
        let (progress_tx, progress_rx) = std::sync::mpsc::channel::<riot::OperationProgress>();
        let progress_stop = stop.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            loop {
                executor.timer(Duration::from_millis(500)).await;
                let mut disconnected = false;
                let mut update = None;
                loop {
                    match progress_rx.try_recv() {
                        Ok(message) => update = Some(message),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if let Some(progress) = update
                    && entity
                        .update(cx, |view, cx| {
                            if view
                                .launch_stop
                                .as_ref()
                                .is_some_and(|stop| Arc::ptr_eq(stop, &progress_stop))
                            {
                                if view.launching
                                    && progress.game_started
                                    && let Some((name, _)) = &view.active_launch
                                {
                                    view.last_played.insert(name.clone(), riot::unix_seconds());
                                    crate::desktop::hide_to_tray();
                                }
                                if progress.game_started {
                                    view.launching = false;
                                }
                                view.status = progress.message;
                                view.error = progress.error;
                                cx.notify();
                            }
                        })
                        .is_err()
                {
                    break;
                }
                if disconnected {
                    break;
                }
            }
        })
        .detach();
        // All process polling and filesystem work stays on the background executor.
        let task = cx.background_executor().spawn(async move {
            let result = riot::recover_sessions(&store).and_then(|()| {
                operation
                    .map(|op| {
                        riot::execute(
                            &store,
                            op,
                            &stop,
                            |progress| {
                                let _ = progress_tx.send(progress);
                            },
                            &mut friend_icons,
                        )
                    })
                    .transpose()
            });
            drop(progress_tx);
            let resume = if detect_resume && result.is_ok() {
                riot::detect_resume(&store)
            } else {
                (None, None)
            };
            let mut cached_friend_icons = HashMap::new();
            let mut cached_friend_images = HashMap::new();
            if detect_resume {
                match store.friend_icons() {
                    Ok(icons) => {
                        for id in icons.values() {
                            if cached_friend_images.contains_key(id) {
                                continue;
                            }
                            if let Some(image) = store
                                .cached_icon(*id)
                                .ok()
                                .flatten()
                                .as_deref()
                                .and_then(decode_friend_icon)
                            {
                                cached_friend_images.insert(*id, Some(image));
                            }
                        }
                        cached_friend_icons = icons;
                    }
                    Err(error) => log::warn!("friends.icon_cache.load.failed error={error}"),
                }
            }
            let list = store.list();
            let active = store.active_profile().ok().flatten();
            let mut avatars = HashMap::new();
            let mut levels = HashMap::new();
            let mut ranks = HashMap::new();
            let mut notes = HashMap::new();
            let mut last_played = HashMap::new();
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
                    if let Ok(Some(timestamp)) = store.last_played(name) {
                        last_played.insert(name.clone(), timestamp);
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
            (
                result,
                list,
                active,
                avatars,
                levels,
                ranks,
                notes,
                last_played,
                resume,
                friend_icons,
                (cached_friend_icons, cached_friend_images),
            )
        });
        cx.spawn(async move |entity, cx| {
            let (
                result,
                list,
                active,
                avatars,
                levels,
                ranks,
                notes,
                last_played,
                (resume, warning),
                friend_icons,
                (cached_friend_icons, cached_friend_images),
            ) = task.await;
            let _ = entity.update(cx, |view, cx| {
                let succeeded = result.is_ok();
                view.busy = false;
                view.close_warning = false;
                view.active_profile = active;
                view.friend_icons.extend(cached_friend_icons);
                view.icon_images.extend(cached_friend_images);
                if let Some(
                    Operation::Launch {
                        name,
                        product: Product::League,
                        ..
                    }
                    | Operation::Resume {
                        name,
                        product: Product::League,
                    },
                ) = &completed_operation
                {
                    let mut missing = Vec::new();
                    for friend in friend_icons {
                        if let Some(id) = friend.icon {
                            view.friend_icons
                                .insert((name.to_lowercase(), friend.name.to_lowercase()), id);
                            missing.push(id);
                        }
                    }
                    view.load_icon_images(missing, cx);
                }
                if matches!(
                    &completed_operation,
                    Some(Operation::Launch { .. } | Operation::Resume { .. })
                ) {
                    view.active_launch = None;
                    view.launch_stop = None;
                    view.queue_prompt = None;
                    crate::desktop::set_minimize_to_tray(false);
                    crate::desktop::set_tracked_game(None);
                }
                view.avatars = avatars;
                view.levels = levels;
                view.ranks = ranks;
                view.notes = notes;
                view.last_played = last_played;
                view.launching = false;
                let initial_shortcut = view.initial_shortcut.take();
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
                    Ok(profiles) => {
                        crate::desktop::set_accounts(profiles.clone());
                        view.profiles = profiles;
                    }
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
                        if initial_shortcut.is_some() {
                            view.status.push_str(
                                " Close the running game before using a desktop shortcut.",
                            );
                        }
                    } else if let Some((name, product)) = initial_shortcut {
                        view.launch_shortcut(&name, product, false, cx);
                    } else {
                        view.sync_chat(cx);
                    }
                } else {
                    view.next_launch = None;
                    view.sync_chat(cx);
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

    fn select_profile(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.set_active_profile(name) {
            Ok(()) => {
                log::info!("active_profile.select name={name:?}");
                self.active_profile = Some(
                    store
                        .existing(name)
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| name.to_owned()),
                );
                self.error = false;
                self.status = format!("Active account is now {name}.");
                if self
                    .retained_roster
                    .as_ref()
                    .is_some_and(|(profile, _)| !profile.eq_ignore_ascii_case(name))
                {
                    self.retained_roster = None;
                }
                self.sync_chat(cx);
            }
            Err(error) => {
                log::error!("active_profile.save.failed error={error}");
                self.error = true;
                self.status = format!("Could not select {name}: {error}");
            }
        }
        cx.notify();
    }

    fn toggle_appear_offline(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if self.appear_offline {
            match store.set_appear_offline(false) {
                Ok(()) => {
                    self.appear_offline = false;
                    log::info!("appear_offline.toggle enabled=false");
                    self.error = false;
                    self.status =
                        "Appear as offline is off. Launches use your normal Riot status.".into();
                    self.sync_chat(cx);
                }
                Err(error) => {
                    log::error!("appear_offline.save.failed error={error}");
                    self.error = true;
                    self.status = format!("Could not save Appear as offline: {error}");
                }
            }
            return;
        }
        if crate::deceive::localhost_resolution_ok() {
            match store.set_appear_offline(true) {
                Ok(()) => {
                    self.appear_offline = true;
                    log::info!("appear_offline.toggle enabled=true");
                    self.error = false;
                    self.status = "Appear as offline is on. Launches open Riot Client through qSwitch's local offline proxy.".into();
                    self.sync_chat(cx);
                }
                Err(error) => {
                    log::error!("appear_offline.save.failed error={error}");
                    self.error = true;
                    self.status = format!("Could not save Appear as offline: {error}");
                }
            }
            return;
        }
        self.busy = true;
        self.error = false;
        self.status =
            "Appear as offline needs a local hosts entry. Approve the Windows administrator prompt to add it.".into();
        let task = cx
            .background_executor()
            .spawn(async { riot::ensure_localhost_resolution() });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |view, cx| {
                view.busy = false;
                match result.and_then(|()| store.set_appear_offline(true)) {
                    Ok(()) => {
                        view.appear_offline = true;
                        log::info!("appear_offline.toggle enabled=true hosts_added=true");
                        view.error = false;
                        view.status = "Added the local hosts entry. Appear as offline is on. Launches open Riot Client through qSwitch's local offline proxy.".into();
                        view.sync_chat(cx);
                    }
                    Err(error) => {
                        log::error!("appear_offline.enable.failed error={error}");
                        view.error = true;
                        view.status = format!("Could not enable Appear as offline: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
                UiAction::OpenFavourites => "open_favourites",
                UiAction::AddFavourite(_) => "add_favourite",
                UiAction::RemoveFavourite(_) => "remove_favourite",
                UiAction::JoinFavourite(_) => "join_favourite",
                UiAction::ToggleTheme => "toggle_theme",
                UiAction::ToggleAppearOffline => "toggle_appear_offline",
                UiAction::Confirm => "confirm",
                UiAction::Cancel => "cancel",
                UiAction::OpenUpdate => "open_update",
                UiAction::DismissUpdate => "dismiss_update",
            },
            self.add_step,
            self.busy,
            self.pending.is_some()
        );
        if self.updating
            || self
                .queue_prompt
                .as_ref()
                .and_then(|prompt| prompt.role_picker)
                .is_some_and(|picker| picker.target == RolePickerTarget::DismissDialog)
            || (self.busy
                && !matches!(
                    action,
                    UiAction::ChangeAccount(_, _)
                        | UiAction::ChooseQueue(_)
                        | UiAction::ToggleRolePicker(_)
                        | UiAction::PickRole(_, _)
                        | UiAction::ToggleStartQueue
                        | UiAction::ToggleTheme
                        | UiAction::OpenFavourites
                        | UiAction::RemoveFavourite(_)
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
                        | UiAction::OpenFavourites
                        | UiAction::RemoveFavourite(_)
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
                if self.favourites_open {
                    self.favourites_open = false;
                    window.focus(&self.focus, cx);
                    cx.notify();
                    return;
                }
                if let Some(picker) = self
                    .queue_prompt
                    .as_mut()
                    .and_then(|prompt| prompt.role_picker.as_mut())
                {
                    picker.retarget(RolePickerTarget::DismissDialog, Instant::now());
                    cx.notify();
                    return;
                }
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
            UiAction::OpenFavourites => {
                self.favourites_open = true;
                self.friend_filter.update(cx, |input, cx| {
                    let length = input.content.encode_utf16().count();
                    input.replace_text_in_range(Some(0..length), "", window, cx);
                });
                self.error = false;
                self.sync_chat(cx);
                self.status = self.friend_status();
                window.focus(&self.friend_filter.focus_handle(cx), cx);
            }
            UiAction::RemoveFavourite(name) => {
                let favourites: Vec<Favourite> = self
                    .favourites
                    .iter()
                    .filter(|known| !known.name.eq_ignore_ascii_case(&name))
                    .cloned()
                    .collect();
                self.store_favourites(favourites, &name, false, cx);
            }
            UiAction::JoinFavourite(name)
                if self.add_step == AddAccountStep::Closed
                    && self.note_edit.is_none()
                    && self.queue_prompt.is_none()
                    && !self.favourites_open =>
            {
                let target = self
                    .favourites
                    .iter()
                    .find(|favourite| favourite.name.eq_ignore_ascii_case(&name))
                    .and_then(|favourite| {
                        favourite_join(
                            favourite,
                            &self.roster,
                            self.chat_profile.as_deref(),
                            &self.profiles,
                        )
                    });
                if let Some((name, join, _)) = target {
                    self.run(
                        Some(Operation::Launch {
                            name,
                            product: Product::League,
                            queue: None,
                            roles: LeagueRoles::default(),
                            start_queue: false,
                            join: Some(join),
                        }),
                        cx,
                    );
                } else {
                    self.error = true;
                    self.status = "That friend's open League lobby is no longer available, or its saved account is missing.".into();
                }
            }
            UiAction::AddFavourite(name) => {
                let Some(profile) = self
                    .chat_profile
                    .clone()
                    .or_else(|| self.active_profile.clone())
                else {
                    self.error = true;
                    self.status =
                        "Select a profile first; friends come from the active account.".into();
                    cx.notify();
                    return;
                };
                let mut favourites = self.favourites.clone();
                if !favourites
                    .iter()
                    .any(|known| known.name.eq_ignore_ascii_case(&name))
                {
                    favourites.push(Favourite {
                        name: name.clone(),
                        profile: Some(profile),
                    });
                }
                self.store_favourites(favourites, &name, true, cx);
                self.status = self.friend_status();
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
                        name: name.clone(),
                        change: false,
                        level: self.levels.get(&name).copied(),
                        start_queue: false,
                        roles: LeagueRoles::default(),
                        role_picker: None,
                    });
                    window.focus(&self.focus, cx);
                } else {
                    self.run(
                        Some(Operation::Launch {
                            name,
                            product,
                            queue: None,
                            roles: LeagueRoles::default(),
                            start_queue: false,
                            join: None,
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
                        name: name.clone(),
                        change: true,
                        level: self.levels.get(&name).copied(),
                        start_queue: false,
                        roles: LeagueRoles::default(),
                        role_picker: None,
                    });
                    window.focus(&self.focus, cx);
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
                        join: None,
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
                    let now = Instant::now();
                    match &mut prompt.role_picker {
                        Some(picker) if picker.target == RolePickerTarget::Open => {
                            if picker.slot == slot {
                                picker.retarget(RolePickerTarget::Closed, now);
                            } else {
                                picker.slot = slot;
                            }
                        }
                        Some(picker) => {
                            picker.slot = slot;
                            picker.retarget(RolePickerTarget::Open, now);
                        }
                        None => {
                            prompt.role_picker = Some(RolePicker {
                                slot,
                                target: RolePickerTarget::Open,
                                started: now,
                                from: 0.,
                            });
                        }
                    }
                    log::info!("game.queue.role_picker slot={slot:?}");
                }
            }
            UiAction::PickRole(slot, role) => {
                if let Some(prompt) = &mut self.queue_prompt
                    && let Some(picker) = &mut prompt.role_picker
                    && picker.slot == slot
                    && picker.target == RolePickerTarget::Open
                {
                    prompt.roles.select(slot == RoleSlot::First, role);
                    picker.retarget(RolePickerTarget::Closed, Instant::now());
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
                let operation = prompt.launch(queue);
                if prompt.change {
                    if let Some(stop) = &self.launch_stop {
                        log::info!(
                            "game.switch.request profile={:?} product={} queue={:?} start_queue={}",
                            prompt.name,
                            Product::League.label(),
                            queue.map(LeagueQueue::id),
                            queue.is_some() && prompt.start_queue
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
                let save = self
                    .store
                    .as_ref()
                    .ok_or_else(|| std::io::Error::other("Profile storage is unavailable."))
                    .and_then(|store| store.set_dark_mode(dark));
                if let Err(error) = save {
                    log::warn!("theme.save.failed error={error}");
                    self.error = true;
                    self.status = format!("Could not save theme: {error}");
                }
                self.dark_mode = Some(dark);
                log::info!("ui.theme.toggle dark={dark}");
                for field in [&self.input, &self.friend_filter] {
                    field.update(cx, |input, _| {
                        input.theme = Some(Theme::from_appearance(dark));
                    });
                }
            }
            UiAction::ToggleAppearOffline
                if self.add_step == AddAccountStep::Closed && self.note_edit.is_none() =>
            {
                self.toggle_appear_offline(cx);
            }
            UiAction::OpenUpdate if self.update_actions_enabled() => self.open_update(cx),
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
            ButtonKind::Tft => (
                rgb(TFT_YELLOW),
                rgb(BRAND_INK),
                rgb(TFT_YELLOW),
                rgb(TFT_YELLOW),
                rgb(BRAND_INK),
                rgb(TFT_YELLOW),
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
            ButtonKind::Primary
                | ButtonKind::Danger
                | ButtonKind::League
                | ButtonKind::Tft
                | ButtonKind::Valorant
        );
        let key_action = action.clone();
        let icon_only = label.is_empty();
        let shortcut = match &action {
            UiAction::Launch(name, product) => Some((name.clone(), *product)),
            _ => None,
        };
        let launching = self.launching
            && shortcut.as_ref().is_some_and(|(name, product)| {
                self.active_launch.as_ref().is_some_and(|(active, game)| {
                    active.eq_ignore_ascii_case(name) && game == product
                })
            });
        let accessible_label = match &action {
            UiAction::Launch(name, product) => format!("Launch {} as {name}", product.label()),
            UiAction::ChangeAccount(name, product) => {
                format!("Change {} account to {name}", product.label())
            }
            UiAction::Delete(name) => format!("Delete profile {name}"),
            UiAction::EditNote(name) => format!("Edit note for {name}"),
            UiAction::JoinFavourite(name) => format!("Launch League and join {name}'s lobby"),
            _ => label.to_owned(),
        };
        let keyboard_enabled = !matches!(action, UiAction::ChooseQueue(_));
        let button = div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(accessible_label)
            .when(!enabled, |b| {
                b.aria_description("Unavailable while another action is active.")
            })
            .tab_stop(enabled && keyboard_enabled)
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
            .opacity(if enabled || launching { 1. } else { 0.42 });
        let button = button.when(launching, |button| {
            let line = div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(2.))
                .bg(fg);
            button.relative().aria_description("Launching game").child(
                line.with_animation(
                    "launch-progress",
                    Animation::new(Duration::from_millis(1000))
                        .repeat()
                        .with_max_fps(30.),
                    |line, time| line.opacity(0.35 + 0.65 * (time * std::f32::consts::PI).sin()),
                ),
            )
        });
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
            let button = if !keyboard_enabled {
                button
            } else if let Some(handle) = focus_handle {
                button.track_focus(handle)
            } else {
                button.focusable()
            };
            button
                .cursor_pointer()
                .when_some(shortcut, |button, (name, product)| {
                    button
                        .aria_description("Right-click to create a desktop shortcut.")
                        .on_mouse_up(
                            MouseButton::Right,
                            cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.create_shortcut(name.clone(), product, cx);
                            }),
                        )
                })
                .hover(move |s| {
                    let s = s
                        .bg(hover_fill)
                        .text_color(hover_fg)
                        .border_color(hover_border);
                    if opacity_hover { s.opacity(0.85) } else { s }
                })
                .when(keyboard_enabled, |button| {
                    button.focus(move |s| {
                        s.border_color(rgb(t.accent_ink))
                            .shadow(focus_ring(t.accent_ink))
                    })
                })
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.act(action.clone(), window, cx);
                }))
                .on_key_down(
                    cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                        if keyboard_enabled
                            && matches!(event.keystroke.key.as_str(), "enter" | "space")
                        {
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
            "NO ALTER EGOS".to_string()
        } else {
            format!("{count:02} ALTER EGOS")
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
                        gpui::img({
                            static LOGO: OnceLock<Arc<gpui::Image>> = OnceLock::new();
                            LOGO.get_or_init(|| {
                                Arc::new(gpui::Image::from_bytes(
                                    gpui::ImageFormat::Png,
                                    include_bytes!("../assets/icon.png").to_vec(),
                                ))
                            })
                            .clone()
                        })
                        .size(px(24.))
                        .flex_shrink_0(),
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
        let selected = self
            .active_profile
            .as_deref()
            .is_some_and(|active| active.eq_ignore_ascii_case(name));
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
        let mut name_line = div()
            .w_full()
            .flex()
            .items_baseline()
            .gap_1()
            .min_w(px(0.))
            .overflow_hidden()
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(font_display())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(26.))
                    .line_height(px(30.))
                    .text_color(rgb(t.ink))
                    .whitespace_nowrap()
                    .group_hover(group.clone(), move |s| s.text_color(rgb(hue_ink)))
                    .child(game_name.to_owned()),
            );
        if let Some(tag) = tag {
            name_line = name_line.child(
                div()
                    .flex_shrink_0()
                    .font_family(font_display())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(26.))
                    .line_height(px(30.))
                    .text_color(t.muted())
                    .whitespace_nowrap()
                    .child(format!("#{tag}")),
            );
        }
        if let Some(note) = self.notes.get(name) {
            name_line = name_line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(6.))
                    .font_family(font_body())
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(t.muted())
                    .whitespace_nowrap()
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
        let name_column = name_column.when_some(self.last_played.get(name), |column, timestamp| {
            let elapsed = riot::unix_seconds().saturating_sub(*timestamp);
            let label = match elapsed {
                0..=59 => "JUST NOW".to_owned(),
                60..=3599 => format!("{} MIN AGO", elapsed / 60),
                3600..=86399 => format!("{} HR AGO", elapsed / 3600),
                _ => format!("{} D AGO", elapsed / 86400),
            };
            column.child(hud_label(format!("LAST PLAYED · {label}"), t.muted()))
        });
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
            .when(selected, |row| {
                row.bg(rgb(hue.fill).opacity(if t.dark { 0.16 } else { 0.10 }))
            })
            .when(!selected, |row| row.hover(move |s| s.bg(rgb(t.bg_sunken))))
            .when(available, |row| {
                let target = name.to_owned();
                row.cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.select_profile(&target, cx);
                    }))
            })
            .when(selected, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.))
                        .bg(rgb(hue.fill)),
                )
            })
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
                let (tft_action, tft_label, tft_icon, tft_change) =
                    launch_button(active, name, Product::Tft);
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
                        ("tft", index),
                        tft_label,
                        Some(tft_icon),
                        ButtonKind::Tft,
                        tft_action,
                        if tft_change { switch_ready } else { available },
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

    fn favourites_panel(&self, available: bool, t: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        let mut body = div()
            .id("favourites")
            .role(gpui::Role::List)
            .aria_label("Favourite friends")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll();
        if self.favourites.is_empty() {
            body = body.child(
                div()
                    .p(px(20.))
                    .font_family(font_body())
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(t.muted())
                    .child("No favourites yet. Add the friends you look for most."),
            );
        }
        let mut favourites: Vec<_> = self
            .favourites
            .iter()
            .enumerate()
            .map(|(index, favourite)| {
                let presence = favourite_presence_or_retained(
                    favourite,
                    self.active_profile.as_deref(),
                    self.chat_profile.as_deref(),
                    &self.roster,
                    self.retained_roster
                        .as_ref()
                        .map(|(profile, roster)| (profile.as_str(), roster)),
                );
                (index, favourite, presence)
            })
            .collect();
        favourites.sort_by_key(|(_, _, presence)| *presence != Some(true));
        for (index, favourite, presence) in favourites {
            let name = &favourite.name;
            let presence_label = match presence {
                Some(true) => "Online",
                Some(false) => "Offline",
                None => "Status unavailable",
            };
            let source = favourite
                .profile
                .as_deref()
                .or(self.active_profile.as_deref());
            let image = source
                .and_then(|source| {
                    self.friend_icons
                        .get(&(source.to_lowercase(), name.to_lowercase()))
                })
                .and_then(|id| self.icon_images.get(id))
                .and_then(|image| image.clone());
            let avatar = div()
                .size(px(32.))
                .flex_shrink_0()
                .border_1()
                .border_color(t.line())
                .bg(rgb(t.bg_sunken))
                .flex()
                .items_center()
                .justify_center()
                .child(match image {
                    Some(image) => gpui::img(image)
                        .size_full()
                        .object_fit(gpui::ObjectFit::Cover)
                        .into_any_element(),
                    None => div()
                        .text_size(px(14.))
                        .text_color(t.muted())
                        .child(
                            name.chars()
                                .next()
                                .unwrap_or('?')
                                .to_uppercase()
                                .to_string(),
                        )
                        .into_any_element(),
                });
            let join = favourite_join(
                favourite,
                &self.roster,
                self.chat_profile.as_deref(),
                &self.profiles,
            );
            let mut label = div().flex_1().min_w(px(0.)).flex().flex_col().child(
                div()
                    .truncate()
                    .font_family(font_body())
                    .text_size(px(14.))
                    .text_color(rgb(t.ink))
                    .child(name.clone()),
            );
            if let Some(profile) = &favourite.profile {
                label = label.child(
                    div()
                        .truncate()
                        .font_family(font_body())
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(t.muted())
                        .child(profile.clone()),
                );
            }
            body = body.child(
                div()
                    .id(("favourite", index))
                    .aria_label(format!("{name}: {presence_label}"))
                    .when_some(presence, |row, online| {
                        row.bg(rgb(if online { PRESENCE_ONLINE } else { t.danger })
                            .opacity(if t.dark { 0.12 } else { 0.08 }))
                    })
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px(px(20.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(t.line())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(avatar)
                            .child(label)
                            .when_some(join, |row, (profile, _, lobby)| {
                                row.child(
                                    self.button(
                                        ("favourite-join", index),
                                        lobby,
                                        Some(Icon::Play),
                                        ButtonKind::League,
                                        UiAction::JoinFavourite(name.clone()),
                                        available,
                                        None,
                                        t,
                                        cx,
                                    )
                                    .px(px(8.))
                                    .flex_shrink_0()
                                    .aria_description(format!(
                                        "Launch League as {profile} and join {name}'s open {lobby} lobby"
                                    )),
                                )
                            })
                            .child(self.button(
                                ("favourite-remove", index),
                                "",
                                Some(Icon::Close),
                                ButtonKind::Outline,
                                UiAction::RemoveFavourite(name.clone()),
                                available,
                                None,
                                t,
                                cx,
                            )
                            .flex_shrink_0()),
                    ),
            );
        }
        div()
            .relative()
            .overflow_hidden()
            .w(px(260.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(t.line())
            .when_some(self.favourite_particles.clone(), |panel, particles| {
                panel.child(particles)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(20.))
                    .border_b_1()
                    .border_color(t.line())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(hud_label("02", t.faint()))
                            .child(hud_label("/", t.faint()))
                            .child(hud_label("FAVOURITES", t.muted())),
                    )
                    .child(hud_label(
                        format!("{:02}", self.favourites.len()),
                        t.faint(),
                    )),
            )
            .child(div().flex_shrink_0().p(px(20.)).child(self.button(
                "add-favourite",
                "ADD TO FAVOURITES",
                Some(Icon::Plus),
                ButtonKind::Outline,
                UiAction::OpenFavourites,
                available,
                None,
                t,
                cx,
            )))
            .child(body)
            .into_any_element()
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
                        if update.can_install() {
                            "UPDATE AND RESTART"
                        } else {
                            "OPEN RELEASE"
                        },
                        Some(Icon::ArrowRight),
                        ButtonKind::Primary,
                        UiAction::OpenUpdate,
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

    fn appear_offline_toggle(
        &self,
        enabled: bool,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let checked = self.appear_offline;
        let toggle = div()
            .id("appear-offline-toggle")
            .role(gpui::Role::Switch)
            .aria_label("Appear as offline")
            .aria_toggled(gpui::accesskit::Toggled::from(checked))
            .when(!enabled, |s| {
                s.aria_description("Unavailable while another action is active.")
            })
            .flex()
            .items_center()
            .gap_2()
            .h(px(48.))
            .px(px(12.))
            .border_1()
            .border_color(t.line())
            .bg(rgb(t.bg_sunken))
            .text_color(rgb(t.ink))
            .font_family(font_mono())
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(px(11.))
            .whitespace_nowrap()
            .opacity(if enabled { 1. } else { 0.42 })
            .child(
                div()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .when(checked, |s| {
                        s.border_color(rgb(t.invert_bg))
                            .bg(rgb(t.invert_bg))
                            .text_color(rgb(t.invert_fg))
                            .child(icon(Icon::Check, 14.))
                    })
                    .when(!checked, |s| s.border_color(t.line_strong()).bg(rgb(t.bg))),
            )
            .child("APPEAR AS OFFLINE");
        let toggle = if enabled {
            toggle
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .hover(move |s| s.border_color(t.line_strong()))
                .focus(move |s| {
                    s.border_color(rgb(t.accent_ink))
                        .shadow(focus_ring(t.accent_ink))
                })
                .on_click(cx.listener(|view, _, window, cx| {
                    view.act(UiAction::ToggleAppearOffline, window, cx);
                }))
                .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        view.act(UiAction::ToggleAppearOffline, window, cx);
                    }
                }))
        } else {
            toggle
        };
        toggle.into_any_element()
    }

    fn status_bar(&self, enabled: bool, t: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        let (label, color, message_color) = if self.error {
            ("ERROR", rgb(t.danger), rgb(t.danger))
        } else if self.busy {
            ("BUSY", rgb(t.accent_ink), t.muted())
        } else {
            ("READY", t.muted(), t.muted())
        };
        div()
            .id("status-bar")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_3()
            .px(px(40.))
            .py(px(8.))
            .border_t_1()
            .border_color(t.line())
            .bg(rgb(t.bg))
            .child(
                div()
                    .id("status")
                    .role(gpui::Role::Status)
                    .aria_label(self.status.clone())
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().size(px(8.)).flex_shrink_0().bg(color))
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
                    ),
            )
            .child(self.appear_offline_toggle(enabled, t, cx))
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
                    .child(hud_label(eyebrow, t.muted()).flex_shrink_0().mr_3())
                    .child(
                        hud_label(
                            if key == "dialog-favourites" {
                                format!(
                                    "ACTIVE: {}",
                                    self.active_profile.as_deref().unwrap_or("None")
                                )
                            } else {
                                "CHANGE PENDING".to_owned()
                            },
                            t.faint(),
                        )
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap(),
                    ),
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
                                    .flex_nowrap()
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
        accessible_label: String,
        action: Option<UiAction>,
        t: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(accessible_label)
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
            .when_some(action, |button, action| {
                button
                    .cursor_pointer()
                    .hover(move |s| s.border_color(rgb(t.accent_ink)))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.act(action.clone(), window, cx);
                    }))
            })
            .child(
                gpui::img(role_icon(role))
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
                prompt.role_picker.is_some_and(|picker| {
                    picker.slot == slot && picker.target == RolePickerTarget::Open
                }),
                format!("{caption}: {}", role.label()),
                Some(UiAction::ToggleRolePicker(slot)),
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

    fn advance_role_picker(&mut self, window: &Window, cx: &App) -> f32 {
        let Some(prompt) = &mut self.queue_prompt else {
            return 0.;
        };
        let Some(picker) = prompt.role_picker else {
            return 0.;
        };
        if let Some(progress) = picker.animated_progress(Instant::now(), cx.reduce_motion()) {
            window.request_animation_frame();
            return progress;
        }
        match picker.target {
            RolePickerTarget::Open => return 1.,
            RolePickerTarget::Closed => prompt.role_picker = None,
            RolePickerTarget::DismissDialog => self.queue_prompt = None,
        }
        0.
    }

    fn queue_role_options(
        &self,
        prompt: &QueuePrompt,
        progress: f32,
        t: Theme,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let picker = prompt.role_picker?;
        let slot = picker.slot;
        let (current, caption) = match slot {
            RoleSlot::First => (prompt.roles.first, "Primary role"),
            RoleSlot::Second => (prompt.roles.second, "Secondary role"),
        };
        let mut options = div()
            .id("role-options")
            .h(px(48.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2();
        for (index, role) in LeagueRole::ALL.into_iter().enumerate() {
            let selected = role == current;
            options = options.child(self.queue_role_square(
                ("role-option", index),
                role,
                selected,
                format!("{caption}: {}", role.label()),
                (picker.target == RolePickerTarget::Open).then_some(UiAction::PickRole(slot, role)),
                t,
                cx,
            ));
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .overflow_hidden()
                .h(px((48. + 12.) * progress))
                .opacity(progress)
                .child(options)
                .into_any_element(),
        )
    }

    fn queue_start_toggle(&self, checked: bool, t: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        div()
            .id("queue-start-toggle")
            .role(gpui::Role::CheckBox)
            .aria_label("Start the queue")
            .aria_toggled(gpui::accesskit::Toggled::from(checked))
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.))
            .h(px(48.))
            .border_1()
            .border_color(t.line())
            .bg(rgb(t.bg_sunken))
            .cursor_pointer()
            .hover(move |s| s.border_color(t.line_strong()))
            .on_click(cx.listener(|view, _, window, cx| {
                view.act(UiAction::ToggleStartQueue, window, cx);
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

    fn dialog_panel(
        &self,
        role_picker_progress: f32,
        t: Theme,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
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
                    "Close League and Riot Client and switch to {}? Choose Client only to open League without a lobby, or pick a queue. Start the queue also begins matchmaking; accept ready checks yourself.",
                    prompt.name
                )
            } else {
                format!(
                    "Launch League as {}? Choose Client only to open League without a lobby, or pick a queue. Start the queue also begins matchmaking; accept ready checks yourself.",
                    prompt.name
                )
            };
            let mut buttons = Vec::new();
            for (index, queue) in LeagueQueue::options(prompt.level)
                .iter()
                .copied()
                .enumerate()
            {
                buttons.push(
                    self.button(
                        ("queue", index),
                        queue.label(),
                        Some(Icon::Play),
                        ButtonKind::League,
                        UiAction::ChooseQueue(Some(queue)),
                        true,
                        None,
                        t,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let client_only = self.button(
                "league-client-only",
                "CLIENT ONLY",
                Some(Icon::Play),
                ButtonKind::Outline,
                UiAction::ChooseQueue(None),
                true,
                None,
                t,
                cx,
            );
            let mut bottom = div().w_full().flex().flex_col();
            if let Some(options) = self.queue_role_options(prompt, role_picker_progress, t, cx) {
                bottom = bottom.child(options);
            }
            let bottom = bottom
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(self.queue_start_toggle(prompt.start_queue, t, cx))
                        .child(client_only),
                )
                .into_any_element();
            return Some(self.dialog_shell(
                "dialog-queue",
                "02 / LEAGUE",
                "League start options",
                body,
                None,
                Some(self.queue_role_boxes(prompt, t, cx)),
                Some(bottom),
                buttons,
                760.,
                t,
            ));
        }
        if self.favourites_open {
            let filter = self.friend_filter.read(cx).content.to_lowercase();
            let mut online = Vec::new();
            let mut offline = Vec::new();
            for friend in &self.roster.friends {
                if !filter.is_empty() && !friend.name.to_lowercase().contains(&filter) {
                    continue;
                }
                if self
                    .favourites
                    .iter()
                    .any(|known| known.name.eq_ignore_ascii_case(&friend.name))
                {
                    continue;
                }
                if friend.online {
                    online.push(friend);
                } else {
                    offline.push(friend);
                }
            }
            let mut list = div()
                .id("friend-picker")
                .role(gpui::Role::List)
                .aria_label("Friends")
                .flex()
                .flex_col()
                .max_h(px(320.))
                .overflow_y_scroll()
                .border_1()
                .border_color(t.line());
            if online.is_empty() && offline.is_empty() {
                list = list.child(
                    div()
                        .p(px(16.))
                        .font_family(font_body())
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(t.muted())
                        .child(if self.roster.friends.is_empty() {
                            self.friend_status()
                        } else {
                            "No friends left to add.".to_owned()
                        }),
                );
            }
            for (index, friend) in online.into_iter().chain(offline).enumerate() {
                let name = friend.name.clone();
                let label = if friend.tagline.is_empty() {
                    friend.name.clone()
                } else {
                    format!("{}#{}", friend.name, friend.tagline)
                };
                list = list.child(
                    div()
                        .id(("friend", index))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px(px(16.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(t.line())
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.bg_sunken)))
                        .child(presence_dot(Some(friend.online), t))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .font_family(font_body())
                                .text_size(px(14.))
                                .text_color(rgb(t.ink))
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(font_mono())
                                .text_size(px(10.))
                                .text_color(t.faint())
                                .child("ADD"),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.act(UiAction::AddFavourite(name.clone()), window, cx);
                        })),
                );
            }
            let buttons = vec![
                self.button(
                    "cancel-favourites",
                    "CLOSE",
                    None,
                    ButtonKind::Outline,
                    UiAction::Cancel,
                    true,
                    Some(&self.dialog_cancel_focus),
                    t,
                    cx,
                )
                .into_any_element(),
            ];
            let field = div()
                .flex()
                .flex_col()
                .gap_3()
                .child(hud_label("SEARCH", t.faint()))
                .child(self.friend_filter.clone())
                .child(list)
                .into_any_element();
            return Some(self.dialog_shell(
                "dialog-favourites",
                "03 / FAVOURITES",
                "Add to favourites",
                self.friend_status(),
                Some(field),
                None,
                None,
                buttons,
                520.,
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
        let role_picker_progress = self.advance_role_picker(window, cx);
        let t = self.theme(window);
        let available = !self.busy
            && self.pending.is_none()
            && self.note_edit.is_none()
            && self.queue_prompt.is_none()
            && self.add_step == AddAccountStep::Closed
            && self.store.is_some();
        let update_actions = self.update_actions_enabled();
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
                            "SAME PLAYER · v{}",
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
                            .child("Launch League, TFT, or Valorant under a saved Riot account. Sessions stay on this PC."),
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
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .when_some(self.particles.clone(), |area, particles| {
                        area.child(particles)
                    })
                    .child(frame),
            )
            .child(self.favourites_panel(available, t, cx));
        if let Some(dialog) = self.dialog_panel(role_picker_progress, t, cx) {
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
                    || view.favourites_open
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
                    if let Some(particles) = &view.favourite_particles {
                        particles.update(cx, |field, _| field.set_mouse(Some(event.position)));
                    }
                }),
            )
            .on_mouse_exit(cx.listener(|view, _: &gpui::MouseExitEvent, _window, cx| {
                if let Some(particles) = &view.particles {
                    particles.update(cx, |field, _| field.set_mouse(None));
                }
                if let Some(particles) = &view.favourite_particles {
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
            .when(self.close_warning, |root| {
                root.child(
                    div()
                        .id("close-warning")
                        .role(gpui::Role::Alert)
                        .flex_shrink_0()
                        .px(px(20.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(t.line_strong())
                        .bg(rgb(t.bg_sunken))
                        .text_color(rgb(t.ink))
                        .text_size(px(13.))
                        .child(close_warning_text(
                            self.active_launch.as_ref().map(|(_, product)| *product),
                        )),
                )
            })
            .child(main)
            .child(self.status_bar(available, t, cx))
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

pub fn open(cx: &mut App, updated_from: Option<u32>, shortcut: Option<(String, Product)>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    let mut animations_enabled = 1i32;
    // The Windows setting is returned through a writable BOOL pointer.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animations_enabled as *mut i32).cast(),
            0,
        )
    };
    if read != 0 {
        cx.set_reduce_motion(animations_enabled == 0);
    }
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
    let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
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
        move |window, cx| cx.new(|cx| Switcher::new(window, cx, shortcut)),
    );
    cx.spawn(async move |cx| match opening.await {
        Ok(_) => {
            if let Some(pid) = updated_from {
                let cleanup = cx
                    .background_executor()
                    .spawn(async move { riot::finish_update(pid) });
                if let Err(error) = cleanup.await {
                    riot::show_error(&error.to_string());
                }
            }
        }
        Err(error) => {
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
    fn role_picker_reverses_from_its_current_height() {
        let started = Instant::now();
        let mut picker = RolePicker {
            slot: RoleSlot::First,
            target: RolePickerTarget::Open,
            started,
            from: 0.,
        };
        let halfway = started + ROLE_PICKER_DURATION / 2;
        assert_eq!(picker.animated_progress(halfway, false), Some(0.875));
        assert_eq!(picker.animated_progress(started, true), None);

        picker.retarget(RolePickerTarget::Closed, halfway);
        assert_eq!(picker.progress(halfway), 0.875);
        let closing_halfway = halfway + ROLE_PICKER_DURATION / 2;
        let closing_progress = picker.progress(closing_halfway);
        assert_eq!(closing_progress, 0.875 * 0.875);
        assert_eq!(picker.progress(halfway + ROLE_PICKER_DURATION), 0.);

        picker.retarget(RolePickerTarget::Open, closing_halfway);
        assert_eq!(picker.progress(closing_halfway), closing_progress);
        assert_eq!(picker.progress(closing_halfway + ROLE_PICKER_DURATION), 1.);

        let fully_open = closing_halfway + ROLE_PICKER_DURATION;
        picker.retarget(RolePickerTarget::Closed, fully_open);
        let dismiss = fully_open + ROLE_PICKER_DURATION / 2;
        picker.retarget(RolePickerTarget::DismissDialog, dismiss);
        assert_eq!(picker.progress(dismiss), 0.875);
        assert_eq!(picker.progress(fully_open + ROLE_PICKER_DURATION), 0.);
        assert_eq!(picker.animated_progress(dismiss, true), None);
    }

    #[test]
    fn client_only_ignores_start_queue_and_still_tracks_league() {
        for change in [false, true] {
            let prompt = QueuePrompt {
                name: "Account".into(),
                change,
                level: None,
                start_queue: true,
                roles: LeagueRoles::default(),
                role_picker: None,
            };
            assert!(matches!(prompt.launch(None), Operation::Launch {
                name, product: Product::League, queue: None, start_queue: false, join: None, ..
            } if name == "Account"));
            assert!(matches!(
                prompt.launch(Some(LeagueQueue::SoloDuo)),
                Operation::Launch {
                    queue: Some(LeagueQueue::SoloDuo),
                    start_queue: true,
                    join: None,
                    ..
                }
            ));
        }
    }

    #[test]
    fn blocked_close_banner_names_the_tracked_game() {
        assert_eq!(
            close_warning_text(Some(Product::League)),
            "League is running. Close League first."
        );
        assert_eq!(
            close_warning_text(Some(Product::Tft)),
            "TFT is running. Close TFT first."
        );
        assert_eq!(
            close_warning_text(Some(Product::Valorant)),
            "Valorant is running. Close Valorant first."
        );
        assert_eq!(
            close_warning_text(None),
            "qSwitch is still working. Wait for it to finish before closing."
        );
    }

    #[test]
    fn favourite_background_requires_current_unambiguous_presence() {
        let favourite = Favourite {
            name: "Friend".into(),
            profile: Some("Source".into()),
        };
        let mut roster = chat::Roster {
            status: Some(chat::Status::Ready),
            friends: vec![chat::Friend {
                name: "Friend".into(),
                online: true,
                ..Default::default()
            }],
        };
        assert_eq!(
            favourite_presence(&favourite, Some("SOURCE"), Some("Source"), &roster),
            Some(true)
        );
        roster.friends[0].online = false;
        assert_eq!(
            favourite_presence(&favourite, Some("Source"), Some("Source"), &roster),
            Some(false)
        );
        assert_eq!(
            favourite_presence(&favourite, Some("Other"), Some("Other"), &roster),
            None
        );
        assert_eq!(
            favourite_presence(&favourite, Some("Source"), Some("Other"), &roster),
            None
        );
        roster.status = Some(chat::Status::Failed);
        assert_eq!(
            favourite_presence(&favourite, Some("Source"), Some("Source"), &roster),
            None
        );
        roster.status = Some(chat::Status::Ready);
        roster.friends.push(roster.friends[0].clone());
        assert_eq!(
            favourite_presence(&favourite, Some("Source"), Some("Source"), &roster),
            None
        );
    }

    #[test]
    fn favourite_background_keeps_pre_launch_status_only_for_same_account() {
        let favourite = Favourite {
            name: "Friend".into(),
            profile: Some("Source".into()),
        };
        let retained = chat::Roster {
            status: Some(chat::Status::Ready),
            friends: vec![chat::Friend {
                name: "Friend".into(),
                online: false,
                ..Default::default()
            }],
        };
        let empty = chat::Roster::default();
        assert_eq!(
            favourite_presence_or_retained(
                &favourite,
                Some("Source"),
                None,
                &empty,
                Some(("Source", &retained)),
            ),
            Some(false)
        );
        assert_eq!(
            favourite_presence_or_retained(
                &favourite,
                Some("Other"),
                None,
                &empty,
                Some(("Source", &retained)),
            ),
            None
        );
        let live = chat::Roster {
            status: Some(chat::Status::Ready),
            friends: vec![chat::Friend {
                name: "Friend".into(),
                online: true,
                ..Default::default()
            }],
        };
        assert_eq!(
            favourite_presence_or_retained(
                &favourite,
                Some("Source"),
                Some("Source"),
                &live,
                Some(("Source", &retained)),
            ),
            Some(true)
        );
    }

    #[test]
    fn favourite_status_only_use_the_selected_source_account() {
        let mut favourite = Favourite {
            name: "Friend".into(),
            profile: Some("Source".into()),
        };
        assert!(favourite_uses_active_account(&favourite, Some("SOURCE")));
        assert!(!favourite_uses_active_account(&favourite, Some("Other")));
        assert!(!favourite_uses_active_account(&favourite, None));
        favourite.profile = None;
        assert!(favourite_uses_active_account(&favourite, Some("Active")));
        assert!(!favourite_uses_active_account(&favourite, None));
    }

    #[test]
    fn favourite_lobby_launch_uses_source_account_without_guessing_names() {
        let favourite = Favourite {
            name: "Alpha".into(),
            profile: Some("SOURCE".into()),
        };
        let profiles = vec!["Source".into(), "Active".into()];
        let mut roster = chat::Roster {
            status: Some(chat::Status::Ready),
            friends: vec![chat::Friend {
                name: "Alpha".into(),
                puuid: "friend-a".into(),
                online: true,
                league_party: Some(chat::LeagueParty {
                    id: "party-a".into(),
                    label: "Flex",
                }),
                ..chat::Friend::default()
            }],
        };
        let (profile, target, label) =
            favourite_join(&favourite, &roster, Some("Active"), &profiles).unwrap();
        assert_eq!(profile, "Source");
        assert_eq!(target.puuid, "friend-a");
        assert_eq!(target.party_id, "party-a");
        assert_eq!(label, "Flex");
        let legacy = Favourite {
            profile: None,
            ..favourite.clone()
        };
        assert_eq!(
            favourite_join(&legacy, &roster, Some("Active"), &profiles)
                .unwrap()
                .0,
            "Active"
        );
        assert!(favourite_join(&legacy, &roster, None, &profiles).is_none());
        assert!(favourite_join(&favourite, &roster, Some("Active"), &profiles[1..]).is_none());
        roster.status = Some(chat::Status::Failed);
        assert!(favourite_join(&favourite, &roster, Some("Active"), &profiles).is_none());
        roster.status = Some(chat::Status::Ready);
        roster.friends[0].online = false;
        assert!(favourite_join(&favourite, &roster, Some("Active"), &profiles).is_none());
        roster.friends[0].online = true;
        let mut duplicate = roster.friends[0].clone();
        duplicate.puuid = "friend-b".into();
        roster.friends.push(duplicate);
        assert!(favourite_join(&favourite, &roster, Some("Active"), &profiles).is_none());
        roster.friends.pop();
        roster.friends[0].league_party = None;
        assert!(favourite_join(&favourite, &roster, Some("Active"), &profiles).is_none());
    }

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
            let size = role_icon(role).size(0);
            assert_eq!(size.width.0, 136);
            assert_eq!(size.height.0, 136);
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
        assert_eq!(label, "LEAGUE");
        assert!(!change);
        assert!(matches!(
            action,
            UiAction::Launch(name, Product::League) if name == "A"
        ));

        let (action, label, _, change) = launch_button(active, "B", Product::Tft);
        assert_eq!(label, "TFT");
        assert!(!change);
        assert!(matches!(
            action,
            UiAction::Launch(name, Product::Tft) if name == "B"
        ));

        let (action, label, _, change) = launch_button(active, "B", Product::Valorant);
        assert_eq!(label, "VALORANT");
        assert!(!change);
        assert!(matches!(
            action,
            UiAction::Launch(name, Product::Valorant) if name == "B"
        ));
        assert!(!launch_button(None, "B", Product::League).3);

        let active = Some(("A", Product::Tft));
        let (action, label, icon, change) = launch_button(active, "B", Product::Tft);
        assert_eq!(label, "CHANGE ACCOUNT");
        assert_eq!(icon, Icon::Refresh);
        assert!(change);
        assert!(matches!(
            action,
            UiAction::ChangeAccount(name, Product::Tft) if name == "B"
        ));
    }
}
