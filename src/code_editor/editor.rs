use crate::ArcOneCallback;
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use leptos::ev;
use leptos::html;
use leptos::portal::Portal;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, HtmlTextAreaElement, KeyboardEvent};

use crate::common::{measure_floating_popup_layout, FloatingPopupLayout};

use super::completion::{
    accept_selected_completion, apply_completion_response, selection_after_edit,
};
use super::diagnostics::{hovered_diagnostics, DiagnosticHover};
use super::history::HistoryEntry;
use super::hover::{
    measure_range, offset_at_point, DescriptionHover, HoverPopup, HoverTrigger, CARET_HOVER_DELAY,
    MOUSE_HOVER_DELAY,
};
use super::keyboard::{is_redo_shortcut, is_undo_shortcut, should_skip_completion_refresh};
use super::popup::CompletionPopup;
use super::scroll::sync_completion_scroll;
use super::service::CodeLanguageService;
use super::text::{
    byte_index_to_utf16_offset, current_selection, cursor_from_text, escape_html_with_breaks,
    indent_selection, outdent_at_cursor, render_diagnostic_lines, render_highlight_lines,
};
use super::types::{
    CodeCompletionItem, CodeCursor, CodeDiagnostic, CodeSelection, CompletionRequest,
    DiagnosticsRequest, DiagnosticsResponse, HighlightRequest, HoverRequest, IndentAction,
    IndentRequest, TextEdit,
};

/// Plain-text code editor with async language services for highlighting and completion.
#[component]
pub fn CodeEditor(
    #[prop(optional, into)] value: MaybeProp<String>,
    #[prop(optional, into)] placeholder: MaybeProp<String>,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] name: Option<String>,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] readonly: bool,
    #[prop(optional)] invalid: bool,
    #[prop(optional)] line_numbers: bool,
    #[prop(optional, default = 2)] tab_size: usize,
    service: Arc<dyn CodeLanguageService>,
    /// Called for each edit applied to the local text buffer.
    #[prop(optional, into)]
    on_input: Option<ArcOneCallback<String>>,
    /// Called once when a modified editing session ends on blur.
    #[prop(optional, into)]
    on_change: Option<ArcOneCallback<String>>,
    /// Diagnostics from outside the language service, such as compilation or test errors.
    ///
    /// They are underlined together with the service's diagnostics and must refer to the
    /// current text; the caller drops them once the text no longer matches.
    #[prop(optional, into)]
    external_diagnostics: Signal<Vec<CodeDiagnostic>>,
) -> impl IntoView {
    // DOM references are used for direct browser integrations: selection,
    // scroll sync, popup positioning, and portal menu scrolling.
    let textarea_ref = NodeRef::<html::Textarea>::new();
    let root_ref = NodeRef::<html::Div>::new();
    let highlight_content_ref = NodeRef::<html::Div>::new();
    let measure_content_ref = NodeRef::<html::Div>::new();
    let completion_list_ref = NodeRef::<html::Div>::new();
    let gutter_ref = NodeRef::<html::Div>::new();
    let diagnostics_content_ref = NodeRef::<html::Div>::new();
    let has_focus = RwSignal::new(false);
    let text = RwSignal::new(
        value
            .try_get_untracked()
            .unwrap_or_default()
            .unwrap_or_default(),
    );
    let highlight_lines = RwSignal::new(
        text.try_with_untracked(|text| render_highlight_lines(text, &[]))
            .unwrap_or_default(),
    );
    let completions = RwSignal::new(Vec::<CodeCompletionItem>::new());
    let completion_replace = RwSignal::new(None::<std::ops::Range<usize>>);
    let completion_open = RwSignal::new(false);
    let completion_index = RwSignal::new(0usize);
    let completion_layout = RwSignal::new(FloatingPopupLayout::default());
    let completion_scroll_request = RwSignal::new(0u64);
    let accept_completion_nonce = RwSignal::new(0u64);
    let diagnostics = RwSignal::new(DiagnosticsResponse::default());
    let diagnostic_hover = RwSignal::new(None::<DiagnosticHover>);
    let description_hover = RwSignal::new(None::<DescriptionHover>);
    let hover_request_id = Rc::new(Cell::new(0u64));
    // Live diagnostics of the service and external ones are shown the same way.
    let all_diagnostics = Memo::new(move |_| {
        let mut items = diagnostics
            .try_with(|response| response.items.clone())
            .unwrap_or_default();
        let _ = external_diagnostics.try_with(|external| {
            for diagnostic in external {
                if !items.contains(diagnostic) {
                    items.push(diagnostic.clone());
                }
            }
        });
        items
    });
    let diagnostic_lines = Memo::new(move |_| {
        all_diagnostics
            .try_with(|items| {
                text.try_with(|text| render_diagnostic_lines(text, items))
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    });
    let selection_state = RwSignal::new(CodeSelection::default());
    let scroll_top_state = RwSignal::new(0i32);
    let scroll_left_state = RwSignal::new(0i32);
    let line_style = RwSignal::new(String::from("--birei-code-editor-line-origin: 50%;"));
    let overlay_transform_style = RwSignal::new(String::new());
    let undo_history = RwSignal::new(VecDeque::<HistoryEntry>::new());
    let redo_history = RwSignal::new(VecDeque::<HistoryEntry>::new());
    let highlight_request_id = Rc::new(Cell::new(0u64));
    let completion_request_id = Rc::new(Cell::new(0u64));
    let diagnostics_request_id = Rc::new(Cell::new(0u64));
    let edit_session_start_text = RwSignal::new(String::new());

    // Root class list mirrors the existing input/textarea state tokens so the
    // editor fits the rest of the component library while inheriting size from
    // its parent.
    let class_name = move || {
        let mut classes = vec!["birei-code-editor"];
        if disabled {
            classes.push("birei-code-editor--disabled");
        }
        if readonly {
            classes.push("birei-code-editor--readonly");
        }
        if invalid {
            classes.push("birei-code-editor--invalid");
        }
        classes.join(" ")
    };
    // Readonly and disabled editors still render their content, but all edit
    // affordances and completion triggers are suppressed.
    let is_interactive = move || !disabled && !readonly;

    // Capture the pointer origin so the animated underline grows from the
    // click position, matching the rest of the form controls.
    let handle_pointer_down = move |event: ev::PointerEvent| {
        if let Some(target) = event
            .current_target()
            .and_then(|target| target.dyn_into::<HtmlElement>().ok())
        {
            let rect = target.get_bounding_client_rect();
            let x = f64::from(event.client_x()) - rect.left();
            line_style.set(format!("--birei-code-editor-line-origin: {x}px;"));
        }
    };

    // External controlled values should replace the local buffer only while
    // the user is not actively editing the textarea.
    Effect::new(move |_| {
        let next = value.try_get().unwrap_or_default().unwrap_or_default();
        if has_focus.try_get().unwrap_or_default()
            || next == text.try_get_untracked().unwrap_or_default()
        {
            return;
        }
        text.set(next);
    });

    // Any transition into readonly/disabled state must immediately hide the
    // completion popup to avoid stale interactive UI.
    Effect::new(move |_| {
        if !is_interactive() {
            completion_open.set(false);
        }
    });

    // Highlight requests are async and versioned so slower responses from an
    // older text revision cannot repaint newer editor content.
    let run_highlight: Rc<dyn Fn(String)> = Rc::new({
        let service = Arc::clone(&service);
        let highlight_request_id = Rc::clone(&highlight_request_id);
        move |next_text: String| {
            let request_id = highlight_request_id.get() + 1;
            highlight_request_id.set(request_id);
            let service = Arc::clone(&service);
            let highlight_request_id_for_task = Rc::clone(&highlight_request_id);
            spawn_local({
                let highlight_lines = highlight_lines;
                async move {
                    let response = service
                        .highlight(HighlightRequest { text: &next_text })
                        .await;
                    if highlight_request_id_for_task.get() != request_id {
                        return;
                    }
                    let _ = highlight_lines
                        .try_set(render_highlight_lines(&next_text, &response.spans));
                }
            });
        }
    });

    // Diagnostics follow the same request-versioning pattern as highlighting.
    let run_diagnostics: Rc<dyn Fn(String)> = Rc::new({
        let service = Arc::clone(&service);
        let diagnostics_request_id = Rc::clone(&diagnostics_request_id);
        move |next_text: String| {
            let request_id = diagnostics_request_id.get() + 1;
            diagnostics_request_id.set(request_id);
            let service = Arc::clone(&service);
            let diagnostics_request_id_for_task = Rc::clone(&diagnostics_request_id);
            // Diagnostics wait for a typing pause; a newer revision supersedes the request.
            set_timeout(
                move || {
                    if diagnostics_request_id_for_task.get() != request_id {
                        return;
                    }
                    spawn_local(async move {
                        let response = service
                            .diagnostics(DiagnosticsRequest { text: &next_text })
                            .await;
                        if diagnostics_request_id_for_task.get() != request_id {
                            return;
                        }
                        let _ = diagnostics.try_set(response);
                    });
                },
                DIAGNOSTICS_DELAY,
            );
        }
    });

    // Completion requests also carry an `allow_open` flag so cursor movement
    // can refresh or close an existing popup without creating a new one.
    let run_completion: Rc<dyn Fn(String, CodeCursor, CodeSelection, bool)> = Rc::new({
        let service = Arc::clone(&service);
        let completion_request_id = Rc::clone(&completion_request_id);
        move |next_text: String, cursor: CodeCursor, selection: CodeSelection, allow_open: bool| {
            let request_id = completion_request_id.get() + 1;
            completion_request_id.set(request_id);
            let service = Arc::clone(&service);
            let completion_request_id_for_task = Rc::clone(&completion_request_id);
            spawn_local({
                let completions = completions;
                let completion_replace = completion_replace;
                let completion_open = completion_open;
                let completion_index = completion_index;
                async move {
                    let response = service
                        .complete(CompletionRequest {
                            text: &next_text,
                            cursor,
                            selection,
                        })
                        .await;
                    if completion_request_id_for_task.get() != request_id {
                        return;
                    }
                    apply_completion_response(
                        response,
                        completions,
                        completion_replace,
                        completion_open,
                        completion_index,
                        completion_scroll_request,
                        allow_open,
                    );
                }
            });
        }
    });

    // Every text revision refreshes highlight and diagnostics; this effect is the only caller,
    // so each revision is highlighted and diagnosed exactly once.
    let run_highlight_effect = Rc::clone(&run_highlight);
    let run_diagnostics_effect = Rc::clone(&run_diagnostics);
    Effect::new(move |_| {
        let next_text = text.try_get().unwrap_or_default();
        run_highlight_effect.as_ref()(next_text.clone());
        run_diagnostics_effect.as_ref()(next_text);
    });

    // The mirrored overlay does not scroll independently. Instead, its inner
    // content is translated to stay pixel-aligned with the real textarea.
    let sync_scroll = move |textarea: &HtmlTextAreaElement| {
        let scroll_top = textarea.scroll_top();
        let scroll_left = textarea.scroll_left();
        overlay_transform_style.set(format!(
            "transform: translate({}px, {}px);",
            -scroll_left, -scroll_top
        ));
        if let Some(gutter) = gutter_ref.try_get_untracked().unwrap_or_default() {
            gutter.set_scroll_top(scroll_top);
        }
    };

    // Popup placement is measured from a hidden mirror that renders the text
    // up to the current caret with matching typography and whitespace rules.
    let position_completion_popup = move |textarea: &HtmlTextAreaElement, cursor_offset: usize| {
        let Some(measure_content) = measure_content_ref.try_get_untracked().unwrap_or_default()
        else {
            return;
        };
        let textarea_value = textarea.value();
        let safe_offset = cursor_offset.min(textarea_value.len());

        measure_content.set_inner_html(&format!(
            r#"{}<span class="birei-code-editor__measure-caret"></span>"#,
            escape_html_with_breaks(&textarea_value[..safe_offset])
        ));
        let Ok(Some(marker)) = measure_content.query_selector(".birei-code-editor__measure-caret")
        else {
            return;
        };

        let marker_rect = marker.get_bounding_client_rect();
        let mut layout = measure_floating_popup_layout(&marker_rect);
        let popup_width = 352.0;
        let viewport_width = web_sys::window()
            .and_then(|window| window.inner_width().ok())
            .and_then(|value| value.as_f64())
            .unwrap_or(marker_rect.right() + popup_width);
        layout.left = layout
            .left
            .clamp(8.0, (viewport_width - popup_width - 8.0).max(8.0));
        layout.width = popup_width;
        completion_layout.set(layout);
    };

    // Every edit updates local state immediately and is exposed as input.
    // Change is emitted separately when the focused edit session ends.
    let emit_input: Rc<dyn Fn(String)> = Rc::new(move |next_text: String| {
        text.set(next_text.clone());
        if let Some(on_input) = on_input.as_ref() {
            on_input.run(next_text);
        }
    });

    // Selection and scroll are cached in signals so history entries and async
    // completions can reason about the current editor state.
    let sync_editor_state = move |textarea: &HtmlTextAreaElement| {
        selection_state.set(current_selection(textarea));
        scroll_top_state.set(textarea.scroll_top());
        scroll_left_state.set(textarea.scroll_left());
    };

    // History snapshots store both text and viewport state so undo/redo feels
    // like moving back through actual editing moments.
    let capture_history_entry: Rc<dyn Fn() -> HistoryEntry> = Rc::new(move || HistoryEntry {
        text: text.try_get_untracked().unwrap_or_default(),
        selection: selection_state.try_get_untracked().unwrap_or_default(),
        scroll_top: scroll_top_state.try_get_untracked().unwrap_or_default(),
        scroll_left: scroll_left_state.try_get_untracked().unwrap_or_default(),
    });

    // Push the current state into undo history while deduplicating identical
    // consecutive snapshots and trimming the history size.
    let push_undo_snapshot: Rc<dyn Fn()> = Rc::new({
        let capture_history_entry = Rc::clone(&capture_history_entry);
        move || {
            let entry = capture_history_entry.as_ref()();
            undo_history.update(|history| {
                if history.back() == Some(&entry) {
                    return;
                }
                push_bounded(history, entry);
            });
            redo_history.update(VecDeque::clear);
        }
    });

    // Central text-edit application used by completions, tab handling,
    // indentation, and future programmatic commands.
    let run_completion_apply = Rc::clone(&run_completion);
    let push_undo_snapshot_apply = Rc::clone(&push_undo_snapshot);
    let emit_input_apply = Rc::clone(&emit_input);
    let apply_edit: Rc<dyn Fn(TextEdit)> = Rc::new(move |edit: TextEdit| {
        let Some(textarea) = textarea_ref.try_get_untracked().unwrap_or_default() else {
            return;
        };
        let mut next_text = textarea.value();
        next_text.replace_range(edit.range.clone(), &edit.replacement);
        push_undo_snapshot_apply.as_ref()();
        textarea.set_value(&next_text);
        let next_cursor = edit
            .cursor
            .unwrap_or(edit.range.start.saturating_add(edit.replacement.len()))
            .min(next_text.len());
        let next_cursor_utf16 = byte_index_to_utf16_offset(&next_text, next_cursor);
        let _ = textarea.set_selection_start(Some(next_cursor_utf16));
        let _ = textarea.set_selection_end(Some(next_cursor_utf16));
        sync_editor_state(&textarea);
        emit_input_apply.as_ref()(next_text.clone());
        // The follow-up completion may reopen the popup within the same tick, so it is placed
        // at the new caret right away instead of relying on the open transition.
        position_completion_popup(&textarea, next_cursor);
        run_completion_apply.as_ref()(
            next_text.clone(),
            cursor_from_text(&next_text, next_cursor),
            selection_after_edit(next_cursor),
            true,
        );
        sync_scroll(&textarea);
    });

    // Undo/redo restore a full history snapshot, including selection and
    // scroll state, instead of trying to replay incremental operations.
    let emit_input_restore = Rc::clone(&emit_input);
    let restore_history_entry: Rc<dyn Fn(HistoryEntry)> = Rc::new(move |entry: HistoryEntry| {
        let Some(textarea) = textarea_ref.try_get_untracked().unwrap_or_default() else {
            return;
        };

        textarea.set_value(&entry.text);
        let selection_start = byte_index_to_utf16_offset(&entry.text, entry.selection.start);
        let selection_end = byte_index_to_utf16_offset(&entry.text, entry.selection.end);
        let _ = textarea.set_selection_start(Some(selection_start));
        let _ = textarea.set_selection_end(Some(selection_end));
        textarea.set_scroll_top(entry.scroll_top);
        textarea.set_scroll_left(entry.scroll_left);

        selection_state.set(entry.selection);
        scroll_top_state.set(entry.scroll_top);
        scroll_left_state.set(entry.scroll_left);
        completion_open.set(false);
        emit_input_restore.as_ref()(entry.text);
        sync_scroll(&textarea);
    });

    // The caret is measured only when the popup opens; while it stays open, input and
    // scrolling keep it in place.
    Effect::new(move |was_open: Option<bool>| {
        let open = completion_open.try_get().unwrap_or_default();
        if open && was_open != Some(true) {
            if let Some(textarea) = textarea_ref.try_get_untracked().flatten() {
                let selection = selection_state.try_get_untracked().unwrap_or_default();
                position_completion_popup(&textarea, selection.end);
            }
        }
        open
    });

    // Mouse acceptance of a completion increments a nonce; this effect turns
    // that signal edge into a single completion acceptance action.
    let apply_edit_effect = Rc::clone(&apply_edit);
    Effect::new(move |_| {
        if accept_completion_nonce.try_get().unwrap_or_default() == 0 {
            return;
        }
        let _ = accept_selected_completion(
            Rc::clone(&apply_edit_effect),
            completions,
            completion_replace,
            completion_open,
            completion_index,
        );
    });

    // Scroll the active popup option into view after the DOM reflects the
    // latest active-state class.
    Effect::new(move |_| {
        let _ = completion_scroll_request.try_get().unwrap_or_default();

        if !completion_open.try_get().unwrap_or_default()
            || completions.try_get().unwrap_or_default().is_empty()
        {
            return;
        }

        let Some(list) = completion_list_ref.try_get().unwrap_or_default() else {
            return;
        };
        let list: HtmlElement = list.unchecked_into();
        if let Some(window) = web_sys::window() {
            let callback = wasm_bindgen::closure::Closure::once_into_js(move || {
                let Ok(Some(option)) =
                    list.query_selector(".birei-code-editor__completion--active")
                else {
                    return;
                };
                let Ok(option) = option.dyn_into::<HtmlElement>() else {
                    return;
                };

                sync_completion_scroll(&list, &option);
            });

            let _ = window
                .set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 0);
        }
    });

    // Shared completion request entry point for keyboard and mouse-driven
    // caret movement. The caller decides whether the popup may open.
    let run_completion_request = Rc::clone(&run_completion);
    let request_completion_from_textarea: Rc<dyn Fn(bool)> = Rc::new(move |allow_open: bool| {
        if !is_interactive() {
            completion_open.set(false);
            return;
        }
        let Some(textarea) = textarea_ref.try_get_untracked().unwrap_or_default() else {
            return;
        };
        let next_text = textarea.value();
        let selection = current_selection(&textarea);
        let cursor = cursor_from_text(&next_text, selection.end);
        if completion_open.try_get_untracked().unwrap_or_default() {
            position_completion_popup(&textarea, selection.end);
        }
        run_completion_request.as_ref()(next_text, cursor, selection, allow_open);
    });

    // Any edit, scroll or focus loss drops the description and a pending request for one.
    let cancel_description: Rc<dyn Fn()> = Rc::new({
        let hover_request_id = Rc::clone(&hover_request_id);
        move || {
            hover_request_id.set(hover_request_id.get() + 1);
            if description_hover.try_with_untracked(Option::is_some) == Some(true) {
                let _ = description_hover.try_set(None);
            }
        }
    });

    // Descriptions are requested once the pointer or caret rests; a newer request or any
    // cancellation supersedes a pending one.
    let schedule_description: Rc<dyn Fn(HoverTrigger)> = Rc::new({
        let service = Arc::clone(&service);
        let hover_request_id = Rc::clone(&hover_request_id);
        move |trigger: HoverTrigger| {
            if disabled {
                return;
            }
            let request_id = hover_request_id.get() + 1;
            hover_request_id.set(request_id);
            let service = Arc::clone(&service);
            let hover_request_id = Rc::clone(&hover_request_id);
            let delay = match trigger {
                HoverTrigger::Mouse { .. } => MOUSE_HOVER_DELAY,
                HoverTrigger::Caret => CARET_HOVER_DELAY,
            };
            set_timeout(
                move || {
                    if hover_request_id.get() != request_id {
                        return;
                    }
                    let Some(current_text) = text.try_get_untracked() else {
                        return;
                    };
                    let offset = match trigger {
                        HoverTrigger::Mouse { x, y } => {
                            let Some(content) = highlight_content_ref.try_get_untracked().flatten()
                            else {
                                return;
                            };
                            let Some((offset, _)) = offset_at_point(&content, &current_text, x, y)
                            else {
                                return;
                            };
                            offset
                        }
                        HoverTrigger::Caret => {
                            // Keyboard caret moves do not update the cached selection.
                            let Some(textarea) = textarea_ref.try_get_untracked().flatten() else {
                                return;
                            };
                            let selection = current_selection(&textarea);
                            if !has_focus.try_get_untracked().unwrap_or_default()
                                || selection.start != selection.end
                                || completion_open.try_get_untracked().unwrap_or_default()
                            {
                                return;
                            }
                            selection.end
                        }
                    };
                    spawn_local(async move {
                        let response = service
                            .hover(HoverRequest {
                                text: &current_text,
                                offset,
                            })
                            .await;
                        if hover_request_id.get() != request_id
                            || text.try_with_untracked(|text| *text == current_text) != Some(true)
                        {
                            return;
                        }
                        let Some(response) =
                            response.filter(|response| !response.documentation.trim().is_empty())
                        else {
                            return;
                        };
                        let Some(measure_content) =
                            measure_content_ref.try_get_untracked().flatten()
                        else {
                            return;
                        };
                        let Some(rect) = measure_range(
                            &measure_content,
                            &current_text,
                            response.range.start,
                            response.range.end,
                        ) else {
                            return;
                        };
                        let _ = description_hover.try_set(Some(DescriptionHover {
                            title: response.title,
                            documentation: response.documentation,
                            trigger,
                            left: rect.left(),
                            right: rect.right(),
                            top: rect.top(),
                            bottom: rect.bottom(),
                        }));
                    });
                },
                delay,
            );
        }
    });

    // Direct text input is the only path that may open a fresh completion
    // popup. It also seeds undo history before mutating the buffer.
    let run_completion_input = Rc::clone(&run_completion);
    let push_undo_snapshot_input = Rc::clone(&push_undo_snapshot);
    let emit_input_handler = Rc::clone(&emit_input);
    let cancel_description_input = Rc::clone(&cancel_description);
    let handle_input = move |event: ev::Event| {
        let _ = diagnostic_hover.try_set(None);
        cancel_description_input.as_ref()();
        if !is_interactive() {
            completion_open.set(false);
            return;
        }
        let textarea = event_target::<HtmlTextAreaElement>(&event);
        let next_text = textarea.value();
        if next_text != text.try_get_untracked().unwrap_or_default() {
            push_undo_snapshot_input.as_ref()();
        }
        let selection = current_selection(&textarea);
        let cursor = cursor_from_text(&next_text, selection.end);
        sync_editor_state(&textarea);
        emit_input_handler.as_ref()(next_text.clone());
        if completion_open.try_get_untracked().unwrap_or_default() {
            position_completion_popup(&textarea, selection.end);
        }
        run_completion_input.as_ref()(next_text, cursor, selection, true);
        sync_scroll(&textarea);
    };

    // Scroll events only keep overlays and popup placement aligned with the
    // real textarea viewport.
    let cancel_description_scroll = Rc::clone(&cancel_description);
    let handle_scroll = move |event: ev::Event| {
        let _ = diagnostic_hover.try_set(None);
        cancel_description_scroll.as_ref()();
        let textarea = event_target::<HtmlTextAreaElement>(&event);
        sync_scroll(&textarea);
        sync_editor_state(&textarea);
        if completion_open.try_get_untracked().unwrap_or_default() {
            let selection = current_selection(&textarea);
            position_completion_popup(&textarea, selection.end);
        }
    };

    // Keyup is used to refresh an already-open popup after caret movement
    // without opening new popups from navigation alone.
    let handle_keyup = {
        let request_completion_from_textarea = Rc::clone(&request_completion_from_textarea);
        let schedule_caret_description = Rc::clone(&schedule_description);
        move |event: KeyboardEvent| {
            // Moving the caret onto an element shows its description after a pause.
            if matches!(
                event.key().as_str(),
                "ArrowLeft"
                    | "ArrowRight"
                    | "ArrowUp"
                    | "ArrowDown"
                    | "Home"
                    | "End"
                    | "PageUp"
                    | "PageDown"
            ) && !completion_open.try_get_untracked().unwrap_or_default()
            {
                schedule_caret_description.as_ref()(HoverTrigger::Caret);
            }
            if !is_interactive() {
                completion_open.set(false);
                return;
            }
            if completion_open.try_get_untracked().unwrap_or_default()
                && matches!(event.key().as_str(), "ArrowDown" | "ArrowUp")
            {
                return;
            }
            if should_skip_completion_refresh(&event.key()) {
                return;
            }
            request_completion_from_textarea.as_ref()(false);
        }
    };

    // Keydown owns undo/redo, popup navigation, acceptance, indentation, and
    // newline behavior before the browser mutates the textarea.
    let apply_edit_keydown = Rc::clone(&apply_edit);
    let restore_history_entry_keydown = Rc::clone(&restore_history_entry);
    let cancel_description_keydown = Rc::clone(&cancel_description);
    let handle_keydown = move |event: KeyboardEvent| {
        if !matches!(event.key().as_str(), "Shift" | "Control" | "Alt" | "Meta") {
            cancel_description_keydown.as_ref()();
        }
        if disabled || readonly {
            return;
        }

        if is_undo_shortcut(&event) {
            event.prevent_default();
            if let Some(previous) = undo_history.try_update(VecDeque::pop_back).flatten() {
                let current = capture_history_entry.as_ref()();
                redo_history.update(|history| push_bounded(history, current));
                restore_history_entry_keydown.as_ref()(previous);
            }
            return;
        }

        if is_redo_shortcut(&event) {
            event.prevent_default();
            if let Some(next) = redo_history.try_update(VecDeque::pop_back).flatten() {
                let current = capture_history_entry.as_ref()();
                undo_history.update(|history| push_bounded(history, current));
                restore_history_entry_keydown.as_ref()(next);
            }
            return;
        }

        if event.key() == "ArrowDown" && completion_open.try_get_untracked().unwrap_or_default() {
            event.prevent_default();
            let len = completions.try_get_untracked().unwrap_or_default().len();
            if len > 0 {
                completion_index.update(|index| *index = (*index + 1).min(len - 1));
                completion_scroll_request.update(|value| *value += 1);
            }
            return;
        }

        if event.key() == "ArrowUp" && completion_open.try_get_untracked().unwrap_or_default() {
            event.prevent_default();
            completion_index.update(|index| *index = index.saturating_sub(1));
            completion_scroll_request.update(|value| *value += 1);
            return;
        }

        if event.key() == "Escape" && completion_open.try_get_untracked().unwrap_or_default() {
            completion_open.set(false);
            return;
        }

        if matches!(event.key().as_str(), "Enter" | "Tab")
            && accept_selected_completion(
                Rc::clone(&apply_edit_keydown),
                completions,
                completion_replace,
                completion_open,
                completion_index,
            )
        {
            event.prevent_default();
            return;
        }

        if event.key() == "Tab" {
            event.prevent_default();
            if let Some(textarea) = textarea_ref.try_get_untracked().unwrap_or_default() {
                let selection = current_selection(&textarea);
                let next_text = textarea.value();
                let indent = " ".repeat(tab_size.max(1));
                let edit = if selection.start != selection.end {
                    indent_selection(&next_text, selection, &indent, event.shift_key())
                } else if event.shift_key() {
                    outdent_at_cursor(&next_text, selection.end, &indent)
                } else {
                    TextEdit {
                        range: selection.end..selection.end,
                        replacement: indent.clone(),
                        cursor: Some(selection.end + indent.len()),
                    }
                };
                apply_edit_keydown.as_ref()(edit);
            }
            return;
        }

        if event.key() == "Enter" {
            event.prevent_default();
            if let Some(textarea) = textarea_ref.try_get_untracked().unwrap_or_default() {
                let next_text = textarea.value();
                let selection = current_selection(&textarea);
                let cursor = cursor_from_text(&next_text, selection.end);
                let service = Arc::clone(&service);
                let apply_edit = Rc::clone(&apply_edit_keydown);
                spawn_local(async move {
                    let response = service
                        .indent(IndentRequest {
                            text: &next_text,
                            cursor,
                            selection: selection.clone(),
                            action: IndentAction::NewLine,
                        })
                        .await;
                    if text.try_get_untracked().is_none() {
                        return;
                    }
                    if let Some(edit) = response.edit {
                        apply_edit.as_ref()(edit);
                    } else {
                        apply_edit.as_ref()(TextEdit {
                            range: selection.end..selection.end,
                            replacement: String::from("\n"),
                            cursor: Some(selection.end + 1),
                        });
                    }
                });
            }
        }
    };

    // Line numbers are derived from the current buffer, never from DOM state.
    // Underlines lie below the textarea, so hovering is resolved from the pointer position.
    let schedule_mouse_description = Rc::clone(&schedule_description);
    let cancel_mouse_description = Rc::clone(&cancel_description);
    let handle_diagnostic_hover = move |event: ev::MouseEvent| {
        let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
        // A description stays open while the pointer is on its element.
        let on_description = description_hover
            .try_with_untracked(|hover| hover.as_ref().is_some_and(|hover| hover.contains(x, y)))
            .unwrap_or_default();
        if !on_description {
            let shown_by_mouse = description_hover
                .try_with_untracked(|hover| {
                    hover
                        .as_ref()
                        .is_some_and(|hover| matches!(hover.trigger, HoverTrigger::Mouse { .. }))
                })
                .unwrap_or_default();
            if shown_by_mouse {
                cancel_mouse_description.as_ref()();
            }
            schedule_mouse_description.as_ref()(HoverTrigger::Mouse { x, y });
        }
        let Some(content) = diagnostics_content_ref.try_get_untracked().flatten() else {
            return;
        };
        let next = all_diagnostics
            .try_with_untracked(|items| {
                if items.is_empty() {
                    return None;
                }
                text.try_with_untracked(|text| hovered_diagnostics(&content, x, y, text, items))
                    .flatten()
            })
            .flatten();
        if diagnostic_hover.try_with_untracked(|current| *current != next) == Some(true) {
            let _ = diagnostic_hover.try_set(next);
        }
    };

    // Counting avoids cloning the buffer, and the memo stops unchanged counts from
    // re-rendering the gutter on every keystroke.
    let line_count = Memo::new(move |_| {
        // Counted like the textarea: a trailing line break starts another (empty) line.
        text.try_with(|text| text.split('\n').count()).unwrap_or(1)
    });
    let content_height_style = move || {
        let line_count = line_count.try_get().unwrap_or(1);
        // 1.426rem is the line height at the font size of 0.92rem, rounded like in the stylesheet.
        format!(
            "--birei-code-editor-content-height: calc({line_count} * round(1.426rem, 1px) + 1.5rem);"
        )
    };

    view! {
        <div
            node_ref=root_ref
            class=class_name
            style=move || format!("{} {}", line_style.try_get().unwrap_or_default(), content_height_style())
            on:pointerdown=handle_pointer_down
        >
            <div
                class="birei-code-editor__surface"
                class:birei-code-editor__surface--with-gutter=line_numbers
            >
                <Show when=move || line_numbers>
                    <div node_ref=gutter_ref class="birei-code-editor__gutter" aria-hidden="true">
                        <For
                            each=move || 1..=line_count.try_get().unwrap_or(1)
                            key=|line| *line
                            children=|line| view! { <span class="birei-code-editor__line-number">{line}</span> }
                        />
                    </div>
                </Show>

                <div class="birei-code-editor__viewport">
                    <div
                        class="birei-code-editor__highlight"
                        aria-hidden="true"
                    >
                        <div
                            node_ref=highlight_content_ref
                            class="birei-code-editor__highlight-content"
                            style=move || overlay_transform_style.try_get().unwrap_or_default()
                        >
                            <For
                                each=move || keyed_lines(highlight_lines.try_get().unwrap_or_default())
                                key=|line| line.clone()
                                children=|(html, _)| view! { <div class="birei-code-editor__line" inner_html=html></div> }
                            />
                        </div>
                    </div>

                    <div class="birei-code-editor__diagnostics" aria-hidden="true">
                        <div
                            node_ref=diagnostics_content_ref
                            class="birei-code-editor__diagnostics-content"
                            style=move || overlay_transform_style.try_get().unwrap_or_default()
                        >
                            <For
                                each=move || keyed_lines(diagnostic_lines.try_get().unwrap_or_default())
                                key=|line| line.clone()
                                children=|(html, _)| view! { <div class="birei-code-editor__line" inner_html=html></div> }
                            />
                        </div>
                    </div>

                    <div class="birei-code-editor__measure" aria-hidden="true">
                        <div
                            node_ref=measure_content_ref
                            class="birei-code-editor__measure-content"
                            style=move || overlay_transform_style.try_get().unwrap_or_default()
                        ></div>
                    </div>

                    <textarea
                        node_ref=textarea_ref
                        class="birei-code-editor__input"
                        id=id
                        name=name
                        spellcheck="false"
                        autocapitalize="off"
                        autocomplete="off"
                        rows=1
                        placeholder=move || placeholder.try_get().unwrap_or_default().unwrap_or_default()
                        prop:value=move || text.try_get().unwrap_or_default()
                        disabled=disabled
                        readonly=readonly
                        aria-invalid=move || if invalid { "true" } else { "false" }
                        on:focus=move |_| {
                            has_focus.set(true);
                            edit_session_start_text.set(text.try_get_untracked().unwrap_or_default());
                            if let Some(textarea) = textarea_ref.try_get_untracked().unwrap_or_default() {
                                sync_editor_state(&textarea);
                            }
                        }
                        on:blur={
                            let cancel_description = Rc::clone(&cancel_description);
                            move |_| {
                            cancel_description.as_ref()();
                            has_focus.set(false);
                            completion_open.set(false);
                            let next_text = text.try_get_untracked().unwrap_or_default();
                            if next_text != edit_session_start_text.try_get_untracked().unwrap_or_default() {
                                if let Some(on_change) = on_change.as_ref() {
                                    on_change.run(next_text);
                                }
                            }
                            }
                        }
                        on:input=handle_input
                        on:scroll=handle_scroll
                        on:mousemove=handle_diagnostic_hover
                        on:mouseleave={
                            let hover_request_id = Rc::clone(&hover_request_id);
                            move |_| {
                                let _ = diagnostic_hover.try_set(None);
                                // Only descriptions shown by the pointer close with it.
                                let shown_by_mouse = description_hover
                                    .try_with_untracked(|hover| {
                                        hover.as_ref().is_some_and(|hover| {
                                            matches!(hover.trigger, HoverTrigger::Mouse { .. })
                                        })
                                    })
                                    .unwrap_or_default();
                                hover_request_id.set(hover_request_id.get() + 1);
                                if shown_by_mouse {
                                    let _ = description_hover.try_set(None);
                                }
                            }
                        }
                        on:mouseup={
                            let schedule_description = Rc::clone(&schedule_description);
                            move |event: ev::MouseEvent| {
                                let textarea = event_target::<HtmlTextAreaElement>(&event);
                                sync_editor_state(&textarea);
                                schedule_description.as_ref()(HoverTrigger::Caret);
                            }
                        }
                        on:click={
                            let request_completion_from_textarea =
                                Rc::clone(&request_completion_from_textarea);
                            move |_| {
                                if completion_open.try_get_untracked().unwrap_or_default() {
                                    request_completion_from_textarea.as_ref()(false);
                                }
                            }
                        }
                        on:keyup=handle_keyup
                        on:keydown=handle_keydown
                    ></textarea>

                </div>
            </div>

            <Show when=move || {
                completion_open.try_get().unwrap_or_default()
                    && completions.try_with(|items| !items.is_empty()).unwrap_or_default()
            }>
                <Portal>
                    <CompletionPopup
                        completions=completions
                        active_index=completion_index
                        layout=completion_layout
                        list_ref=completion_list_ref
                        on_accept=move |index: usize| {
                            if !is_interactive() {
                                return;
                            }
                            completion_index.set(index);
                            accept_completion_nonce.update(|value| *value += 1);
                        }
                    />
                </Portal>
            </Show>

            <Show when=move || {
                diagnostic_hover.try_with(Option::is_some).unwrap_or_default()
                    || description_hover.try_with(Option::is_some).unwrap_or_default()
            }>
                <Portal>
                    <HoverPopup diagnostics=diagnostic_hover description=description_hover />
                </Portal>
            </Show>
        </div>
    }
}

/// Keys overlay lines by their HTML and its occurrence, so inserting or removing a line keeps
/// the DOM of all unchanged lines, also of repeated ones such as blank lines.
fn keyed_lines(lines: Vec<String>) -> Vec<(String, usize)> {
    let mut seen = std::collections::HashMap::<String, usize>::new();
    lines
        .into_iter()
        .map(|line| {
            let occurrence = seen.entry(line.clone()).or_default();
            *occurrence += 1;
            (line, *occurrence)
        })
        .collect()
}

/// Typing pause before diagnostics are requested.
const DIAGNOSTICS_DELAY: Duration = Duration::from_millis(250);

/// Maximum number of undo or redo snapshots kept per editor.
const HISTORY_LIMIT: usize = 200;

/// Appends a history snapshot and drops the oldest one beyond [`HISTORY_LIMIT`].
fn push_bounded(history: &mut VecDeque<HistoryEntry>, entry: HistoryEntry) {
    history.push_back(entry);
    if history.len() > HISTORY_LIMIT {
        history.pop_front();
    }
}
