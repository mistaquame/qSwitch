// Text editing adapted from GPUI 0.3.0 examples/input.rs (Apache-2.0).
use std::{collections::HashMap, ops::Range, path::Path, sync::Arc};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, StyledImage, TextRun, UTF16Selection, UnderlineStyle, Window,
    WindowBounds, WindowOptions, actions, div, fill, point, prelude::*, px, relative, rgb, size,
};
use unicode_segmentation::*;

actions!(navigation, [NextControl, PreviousControl]);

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
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_pos, bounds.top()),
                        size(px(2.), bounds.bottom() - bounds.top()),
                    ),
                    gpui::blue(),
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
                    rgb(0x2d81ff).opacity(0.35),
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
        let dark = matches!(
            _window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let ink = if dark { 0xf2f1ee } else { 0x101014 };
        let bg = if dark { 0x060607 } else { 0xe9e8e4 };
        div()
            .id("profile-name")
            .role(gpui::Role::TextInput)
            .aria_label("Account name")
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
            .border_color(rgb(ink))
            .focus(|s| s.border_color(rgb(0x2d81ff)).border_2())
            .text_color(rgb(ink))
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
            .bg(rgb(bg))
            .line_height(px(30.))
            .text_size(px(16.))
            .child(
                div()
                    .h(px(30. + 4. * 2.))
                    .w_full()
                    .p(px(4.))
                    .bg(rgb(bg))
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
    profiles::{Store, validate_name},
    riot::{self, Operation, Product},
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
    Confirm,
    Cancel,
    Refresh,
}

#[derive(Clone, Copy, Debug)]
enum WindowControl {
    Minimize,
    Maximize,
    Close,
}

fn window_icon(control: WindowControl, maximized: bool) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let p = |x, y| bounds.origin + point(px(x), px(y));
            let mut path = gpui::PathBuilder::stroke(px(2.));
            match control {
                WindowControl::Minimize => {
                    path.move_to(p(3., 11.));
                    path.line_to(p(13., 11.));
                }
                WindowControl::Maximize if maximized => {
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
                WindowControl::Maximize => {
                    path.move_to(p(3., 3.));
                    path.line_to(p(13., 3.));
                    path.line_to(p(13., 13.));
                    path.line_to(p(3., 13.));
                    path.close();
                }
                WindowControl::Close => {
                    path.move_to(p(3., 3.));
                    path.line_to(p(13., 13.));
                    path.move_to(p(13., 3.));
                    path.line_to(p(3., 13.));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(16.))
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

pub struct Switcher {
    focus: FocusHandle,
    store: Option<Store>,
    profiles: Vec<String>,
    avatars: HashMap<String, Arc<Path>>,
    input: Entity<TextInput>,
    add_step: AddAccountStep,
    pending: Option<(Operation, String)>,
    busy: bool,
    status: String,
    error: bool,
}

impl Switcher {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let input = cx.new(|cx| TextInput {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: "".into(),
            placeholder: "Account name".into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
        });
        let (store, status, error) = match riot::store() {
            Ok(store) => (Some(store), "Loading profiles…".into(), false),
            Err(error) => (None, error.to_string(), true),
        };
        let mut view = Self {
            focus,
            store,
            profiles: vec![],
            avatars: HashMap::new(),
            input,
            add_step: AddAccountStep::Closed,
            pending: None,
            busy: false,
            status,
            error,
        };
        view.run(None, cx);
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

    fn window_control(
        &mut self,
        control: WindowControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        log::debug!("ui.window.control action={control:?}");
        match control {
            WindowControl::Minimize => window.minimize_window(),
            WindowControl::Maximize => window.zoom_window(),
            WindowControl::Close => {
                if self.allow_close(cx) {
                    window.remove_window();
                }
            }
        }
        cx.notify();
    }

    fn window_button(
        &self,
        control: WindowControl,
        window: &Window,
        dark: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let maximized = window.is_maximized();
        let (id, label, area) = match control {
            WindowControl::Minimize => (
                "window-minimize",
                "Minimize window",
                gpui::WindowControlArea::Min,
            ),
            WindowControl::Maximize => (
                "window-maximize",
                if maximized {
                    "Restore window"
                } else {
                    "Maximize window"
                },
                gpui::WindowControlArea::Max,
            ),
            WindowControl::Close => (
                "window-close",
                "Close window",
                gpui::WindowControlArea::Close,
            ),
        };
        let ink = if dark { 0xf2f1ee } else { 0x101014 };
        let bg = if dark { 0x121316 } else { 0xf2f1ee };
        let hover_bg = if matches!(control, WindowControl::Close) {
            if dark { 0xff6259 } else { 0xb3261e }
        } else {
            ink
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
            .border_color(rgb(ink).opacity(0.16))
            .text_color(rgb(ink))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover_bg)).text_color(rgb(bg)))
            .focus(|s| s.border_color(rgb(0x2d81ff)).border_2())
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
            .child(window_icon(control, maximized))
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
            Some(Operation::Launch { name, product }) => format!(
                "Launching {} as {name}. Tracking the game until exit, then backing up. Keep qSwitch open.",
                product.label()
            ),
            Some(_) => "Working… Closing Riot processes and updating local session data.".into(),
            None => "Loading profiles…".into(),
        };
        let completed_operation = operation.clone();
        // All process polling and filesystem work stays on the background executor.
        let task = cx.background_executor().spawn(async move {
            let result = operation.map(|op| riot::execute(&store, op)).transpose();
            let list = store.list();
            let mut avatars = HashMap::new();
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
                }
            }
            (result, list, avatars)
        });
        cx.spawn(async move |entity, cx| {
            let (result, list, avatars) = task.await;
            let _ = entity.update(cx, |view, cx| {
                view.busy = false;
                view.avatars = avatars;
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
                UiAction::Confirm => "confirm",
                UiAction::Cancel => "cancel",
                UiAction::Refresh => "refresh",
            },
            self.add_step,
            self.busy,
            self.pending.is_some()
        );
        if self.busy
            || (self.pending.is_some() && !matches!(action, UiAction::Confirm | UiAction::Cancel))
        {
            log::debug!("ui.action.ignored reason=busy_or_confirmation");
            return;
        }
        match action {
            UiAction::Add if self.add_step == AddAccountStep::Closed => {
                self.input.update(cx, |input, cx| {
                    let length = input.content.encode_utf16().count();
                    input.replace_text_in_range(Some(0..length), "", window, cx);
                });
                self.add_step = AddAccountStep::Choose;
                self.error = false;
                self.status = "Choose how to add a Riot account.".into();
                window.focus(&self.focus, cx);
            }
            UiAction::SaveCurrent if self.add_step == AddAccountStep::Choose => {
                self.add_step = AddAccountStep::Name;
                self.error = false;
                self.status = "Name your current Riot login, then choose Save account.".into();
                window.focus(&self.input.focus_handle(cx), cx);
            }
            UiAction::SignedIn if self.add_step == AddAccountStep::SignIn => {
                self.add_step = AddAccountStep::Name;
                self.status = "Name the account you just signed into, then choose Save account.".into();
                window.focus(&self.input.focus_handle(cx), cx);
            }
            UiAction::Cancel => {
                if self.pending.take().is_none() {
                    self.add_step = AddAccountStep::Closed;
                }
                if self.add_step == AddAccountStep::Name {
                    window.focus(&self.input.focus_handle(cx), cx);
                } else {
                    window.focus(&self.focus, cx);
                }
            }
            UiAction::Save if self.add_step == AddAccountStep::Name => {
                let name = match validate_name(&self.input.read(cx).content) {
                    Ok(name) => name,
                    Err(error) => { log::warn!("account.name.rejected error={error}"); self.error = true; self.status = error.to_string(); window.focus(&self.input.focus_handle(cx), cx); cx.notify(); return; }
                };
                let overwrite = self.profiles.iter().any(|n| n.to_uppercase() == name.to_uppercase());
                let operation = Operation::Save { name: name.clone(), overwrite };
                window.focus(&self.focus, cx);
                if overwrite { self.pending = Some((operation, format!("Overwrite saved account {name} with the current Riot login? Its saved session will be replaced."))); }
                else { self.run(Some(operation), cx); }
            }
            UiAction::Prepare if self.add_step == AddAccountStep::Choose => self.pending = Some((Operation::Prepare, "Close Riot processes and clear the active local login to sign into another account? Saved accounts stay intact. If you have not saved the current login yet, cancel and choose Save current login first.".into())),
            UiAction::Delete(name) if self.add_step == AddAccountStep::Closed => self.pending = Some((Operation::Delete(name.clone()), format!("Close Riot processes and delete saved profile {name}? This removes its local session backup. The active Riot session stays intact."))),
            UiAction::Confirm => {
                if let Some((operation, _)) = self.pending.take() { window.focus(&self.focus, cx); self.run(Some(operation), cx); }
            }
            UiAction::Launch(name, product) if self.add_step == AddAccountStep::Closed => self.run(Some(Operation::Launch { name, product }), cx),
            UiAction::Refresh if self.add_step == AddAccountStep::Closed => self.run(None, cx),
            _ => { log::debug!("ui.action.ignored reason=inapplicable_step"); return; },
        }
        log::debug!(
            "ui.action.complete add_step={:?} confirmation={}",
            self.add_step,
            self.pending.is_some()
        );
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        action: UiAction,
        enabled: bool,
        dark: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let ink = if dark { 0xf2f1ee } else { 0x101014 };
        let bg = if dark { 0x121316 } else { 0xf2f1ee };
        let key_action = action.clone();
        let accessible_label = match &action {
            UiAction::Launch(name, product) => format!("Launch {} as {name}", product.label()),
            UiAction::Delete(name) => format!("Delete profile {name}"),
            _ => label.to_owned(),
        };
        div()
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
            .h(px(48.))
            .px_4()
            .border_1()
            .border_color(rgb(ink).opacity(0.4))
            .font_family("Consolas")
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::BOLD)
            .opacity(if enabled { 1. } else { 0.4 })
            .child(label)
            .when(enabled, |button| {
                button
                    .focusable()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(ink)).text_color(rgb(bg)))
                    .focus(|s| s.border_color(rgb(0x2d81ff)).border_2())
                    .on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.act(action.clone(), window, cx)
                        }),
                    )
                    .on_key_down(cx.listener(
                        move |view, event: &gpui::KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                view.act(key_action.clone(), window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
            })
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let bg = if dark { 0x121316 } else { 0xf2f1ee };
        let ink = if dark { 0xf2f1ee } else { 0x101014 };
        let danger = if dark { 0xff6259 } else { 0xb3261e };
        let available = !self.busy
            && self.pending.is_none()
            && self.add_step == AddAccountStep::Closed
            && self.store.is_some();
        let mut list = div()
            .id("profiles")
            .role(gpui::Role::List)
            .aria_label("Saved profiles")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .border_x_1()
            .border_color(rgb(ink).opacity(0.16));
        if self.profiles.is_empty() {
            list = list.child(div().p_8().child(div().text_size(px(30.)).child("No accounts yet.")).child(div().mt_4().text_color(rgb(ink).opacity(0.62)).child("Choose Add account to save your current login or sign into another Riot account.")));
        }
        for (index, name) in self.profiles.iter().enumerate() {
            let hue = [0x2f7bf5, 0xe8573f, 0x8b5cf6, 0xf2a516][index % 4];
            let placeholder = move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family("Consolas")
                    .text_size(px(11.))
                    .bg(rgb(hue))
                    .text_color(rgb(0x000000))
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
            list = list.child(
                div()
                    .id(("profile", index))
                    .role(gpui::Role::ListItem)
                    .aria_label(name.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_4()
                    .p_6()
                    .border_b_1()
                    .border_color(rgb(ink).opacity(0.16))
                    .child(
                        div()
                            .size(px(48.))
                            .border_1()
                            .border_color(rgb(ink).opacity(0.16))
                            .overflow_hidden()
                            .child(avatar),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(130.))
                            .text_size(px(28.))
                            .child(name.clone()),
                    )
                    .child(self.button(
                        ("league", index),
                        "LAUNCH LEAGUE",
                        UiAction::Launch(name.clone(), Product::League),
                        available,
                        dark,
                        cx,
                    ))
                    .child(self.button(
                        ("valorant", index),
                        "LAUNCH VALORANT",
                        UiAction::Launch(name.clone(), Product::Valorant),
                        available,
                        dark,
                        cx,
                    ))
                    .child(div().text_color(rgb(danger)).child(self.button(
                        ("delete", index),
                        "DELETE",
                        UiAction::Delete(name.clone()),
                        available,
                        dark,
                        cx,
                    ))),
            );
        }
        let mut panel = div().id("panel").flex().flex_col().gap_4();
        if let Some((_, message)) = &self.pending {
            panel = panel
                .role(gpui::Role::AlertDialog)
                .aria_label("Confirm session change")
                .aria_description(message.clone())
                .p_6()
                .border_1()
                .border_color(rgb(ink).opacity(0.4))
                .child(div().text_size(px(24.)).child("Confirm session change"))
                .child(message.clone())
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(self.button(
                            "cancel-confirm",
                            "CANCEL",
                            UiAction::Cancel,
                            true,
                            dark,
                            cx,
                        ))
                        .child(div().text_color(rgb(danger)).child(self.button(
                            "confirm",
                            "CONFIRM",
                            UiAction::Confirm,
                            true,
                            dark,
                            cx,
                        ))),
                );
        } else if self.add_step != AddAccountStep::Closed {
            panel = panel
                .role(gpui::Role::Dialog)
                .p_6()
                .border_1()
                .border_color(rgb(ink).opacity(0.4));
            panel = match self.add_step {
                AddAccountStep::Choose => panel
                    .aria_label("Add account")
                    .child(div().text_size(px(24.)).child("Add account"))
                    .child("Already signed into the account you want? Save the current login. Otherwise, sign into another account through Riot Client.")
                    .child(div().flex().flex_wrap().gap_3()
                        .child(self.button("save-current", "SAVE CURRENT LOGIN", UiAction::SaveCurrent, !self.busy, dark, cx))
                        .child(self.button("another-account", "LOG INTO ANOTHER ACCOUNT", UiAction::Prepare, !self.busy, dark, cx))
                        .child(self.button("cancel-add", "CANCEL", UiAction::Cancel, !self.busy, dark, cx))),
                AddAccountStep::SignIn => panel
                    .aria_label("Sign into Riot Client")
                    .child(div().text_size(px(24.)).child("Sign into Riot Client"))
                    .child("In the Riot Client window, log into your next account with Stay signed in checked. Then return here. Your saved accounts stay intact; do not click Sign Out.")
                    .child(div().flex().flex_wrap().gap_3()
                        .child(self.button("signed-in", "I'VE SIGNED IN", UiAction::SignedIn, !self.busy, dark, cx))
                        .child(self.button("cancel-add", "CANCEL", UiAction::Cancel, !self.busy, dark, cx))),
                AddAccountStep::Name => panel
                    .aria_label("Save account")
                    .child(div().text_size(px(24.)).child("Save account"))
                    .child("Give this Riot login a name. Stay signed in must be checked; saving closes Riot Client and captures the current login.")
                    .when(!self.busy, |panel| panel.child(self.input.clone()))
                    .when(self.busy, |panel| panel.child("Saving account…"))
                    .child(div().flex().flex_wrap().gap_3()
                        .child(self.button("cancel-add", "CANCEL", UiAction::Cancel, !self.busy, dark, cx))
                        .child(self.button("save", "SAVE ACCOUNT", UiAction::Save, !self.busy, dark, cx))),
                AddAccountStep::Closed => panel,
            };
        }
        div()
            .id("qswitch")
            .role(gpui::Role::Application)
            .aria_label("qSwitch")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &NextControl, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousControl, window, cx| window.focus_prev(cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(bg))
            .text_color(rgb(ink))
            .font_family("Segoe UI")
            .child(
                div()
                    .id("titlebar")
                    .role(gpui::Role::Toolbar)
                    .aria_label("Window controls")
                    .h(px(48.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(rgb(ink).opacity(0.16))
                    .child(
                        div()
                            .id("window-drag")
                            .window_control_area(gpui::WindowControlArea::Drag)
                            .h_full()
                            .flex_1()
                            .flex()
                            .items_center()
                            .px_6()
                            .font_family("Consolas")
                            .text_size(px(11.))
                            .child("qSwitch / RIOT ACCOUNT PROFILES"),
                    )
                    .child(self.window_button(WindowControl::Minimize, window, dark, cx))
                    .child(self.window_button(WindowControl::Maximize, window, dark, cx))
                    .child(self.window_button(WindowControl::Close, window, dark, cx)),
            )
            .child(
                div()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_size(px(40.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child("Profiles. One switch."),
                    )
                    .child(
                        div()
                            .text_color(rgb(ink).opacity(0.62))
                            .child("Launch League or Valorant with a saved Riot account."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .child(self.button(
                                "add",
                                "ADD ACCOUNT",
                                UiAction::Add,
                                available,
                                dark,
                                cx,
                            ))
                            .child(self.button(
                                "refresh",
                                "REFRESH",
                                UiAction::Refresh,
                                available,
                                dark,
                                cx,
                            )),
                    )
                    .child(panel),
            )
            .child(list)
            .child(
                div()
                    .id("status")
                    .role(gpui::Role::Status)
                    .aria_label(self.status.clone())
                    .p_4()
                    .border_t_1()
                    .border_color(rgb(ink).opacity(0.16))
                    .text_size(px(13.))
                    .text_color(rgb(if self.error { danger } else { ink }))
                    .child(format!(
                        "{} / {}",
                        if self.error {
                            "ERROR"
                        } else if self.busy {
                            "BUSY"
                        } else {
                            "STATUS"
                        },
                        self.status
                    )),
            )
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
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(ink).opacity(0.16))
                        .font_family("Consolas")
                        .text_size(px(11.))
                        .text_color(rgb(ink).opacity(0.62))
                        .child(location),
                )
            })
    }
}

pub fn open(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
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
            overwrite: false,
        };
        assert_eq!(step.after_operation(&save, true), AddAccountStep::SignIn);
    }

    #[test]
    fn failed_save_keeps_the_name_step_open_for_retry() {
        for overwrite in [false, true] {
            let save = Operation::Save {
                name: "Main".into(),
                overwrite,
            };
            let step = AddAccountStep::Name;
            assert_eq!(step.after_operation(&save, false), step);
            assert_eq!(step.after_operation(&save, true), AddAccountStep::Closed);
        }
    }
}
