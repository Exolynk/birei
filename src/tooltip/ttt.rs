use std::sync::atomic::{AtomicUsize, Ordering};

use leptos::html;
use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::KeyboardEvent;

use crate::common::{measure_tooltip_layout, FloatingTooltipLayout, TooltipPlacement};

static TOOLTIP_ID_COUNTER: AtomicUsize = AtomicUsize::new(1);

#[derive(Clone)]
struct TooltipState {
    // Current floating layout result used by the portaled popup.
    layout: RwSignal<FloatingTooltipLayout>,
    // Pending delayed-open timer so hover exit can cancel the tooltip before it appears.
    open_timeout: RwSignal<Option<i32>>,
}

/// Delayed hover/focus tooltip with plain-text content.
#[component]
pub fn Tooltip(
    /// Element that owns the tooltip interaction.
    children: Children,
    /// Plain-text tooltip content.
    #[prop(into)]
    content: Signal<String>,
    /// Preferred tooltip placement.
    #[prop(optional)]
    placement: TooltipPlacement,
    /// Delay before opening on hover in milliseconds.
    #[prop(optional, default = 1000)]
    delay_ms: i32,
    /// Makes the trigger wrapper a tab stop. Disable it when the trigger is focusable itself.
    #[prop(optional, default = true)]
    focusable: bool,
    /// Additional class names applied to the trigger wrapper.
    #[prop(optional, into)]
    class: Option<String>,
) -> impl IntoView {
    let trigger_ref = NodeRef::<html::Span>::new();
    let tooltip_ref = NodeRef::<html::Div>::new();
    let is_open = RwSignal::new(false);
    // Each tooltip instance gets a stable unique id so `aria-describedby` points to the portaled
    // popup element even when multiple tooltips exist on the page.
    let tooltip_id = format!(
        "birei-tooltip-{}",
        TOOLTIP_ID_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let tooltip_id_for_aria = tooltip_id.clone();
    let tooltip_id_for_popup = tooltip_id.clone();
    let state = TooltipState {
        layout: RwSignal::new(FloatingTooltipLayout::default()),
        open_timeout: RwSignal::new(None),
    };

    // Trigger wrapper classes are centralized here so consumers can extend the outer inline wrapper.
    let class_name = move || {
        let mut classes = vec!["birei-tooltip"];
        if let Some(class) = class.as_deref() {
            classes.push(class);
        }
        classes.join(" ")
    };

    let clear_pending_open = {
        let state = state.clone();
        move || {
            // Hover-open is delayed, so leaving the trigger needs to cancel any outstanding timer.
            let Some(timeout_id) = state.open_timeout.try_get_untracked().unwrap_or_default()
            else {
                return;
            };
            let _ = state.open_timeout.try_set(None);
            if let Some(window) = web_sys::window() {
                window.clear_timeout_with_handle(timeout_id);
            }
        }
    };

    let close_tooltip = {
        move || {
            // Closing always clears the pending timer first so we cannot reopen immediately after exit.
            clear_pending_open();
            is_open.set(false);
        }
    };

    let update_tooltip_layout = {
        let state = state.clone();
        move || {
            // The popup is rendered in a portal, so positioning has to be recomputed from the
            // trigger and popup bounds instead of relying on normal flow layout.
            let Some(trigger) = trigger_ref.try_get_untracked().unwrap_or_default() else {
                return;
            };
            let Some(tooltip) = tooltip_ref.try_get_untracked().unwrap_or_default() else {
                return;
            };

            let trigger_rect = trigger.get_bounding_client_rect();
            let tooltip_width = f64::from(tooltip.offset_width());
            let tooltip_height = f64::from(tooltip.offset_height());
            state.layout.set(measure_tooltip_layout(
                &trigger_rect,
                tooltip_width,
                tooltip_height,
                placement,
            ));
        }
    };

    let open_tooltip = {
        move || {
            // Focus-based opening is immediate for keyboard accessibility.
            clear_pending_open();
            is_open.set(true);
        }
    };

    let schedule_open = {
        let state = state.clone();
        move || {
            // Pointer hover uses a delayed open to reduce noisy tooltips during casual pointer movement.
            clear_pending_open();

            let Some(window) = web_sys::window() else {
                is_open.set(true);
                return;
            };

            let callback = wasm_bindgen::closure::Closure::once_into_js({
                let is_open = is_open;
                move || {
                    let _ = is_open.try_set(true);
                }
            });

            if let Ok(timeout_id) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.unchecked_ref(),
                delay_ms,
            ) {
                state.open_timeout.set(Some(timeout_id));
            }
        }
    };

    // Ensure we never leave browser timeouts behind when the trigger unmounts.
    on_cleanup(clear_pending_open);

    // Once the tooltip is open, keep its portaled position synced to viewport resize and scroll.
    Effect::new(move |_| {
        if !is_open.try_get().unwrap_or_default() {
            return;
        }

        let Some(_tooltip) = tooltip_ref.try_get().unwrap_or_default() else {
            return;
        };

        update_tooltip_layout();

        let resize_handle =
            window_event_listener_untyped("resize", move |_| update_tooltip_layout());
        let scroll_handle =
            window_event_listener_untyped("scroll", move |_| update_tooltip_layout());

        on_cleanup(move || {
            resize_handle.remove();
            scroll_handle.remove();
        });
    });

    view! {
        <span
            class=class_name
            node_ref=trigger_ref
            tabindex=focusable.then_some("0")
            aria-describedby=move || if is_open.try_get().unwrap_or_default() { tooltip_id_for_aria.clone() } else { String::new() }
            // Pointer and focus interactions intentionally differ: hover is delayed, focus is immediate.
            on:pointerenter=move |_| schedule_open()
            on:pointerleave=move |_| close_tooltip()
            on:focusin=move |_| open_tooltip()
            on:focusout=move |_| close_tooltip()
            on:keydown=move |event: KeyboardEvent| {
                // Escape gives keyboard users an explicit dismissal path while staying on the trigger.
                if event.key() == "Escape" && is_open.try_get_untracked().unwrap_or_default() {
                    event.prevent_default();
                    close_tooltip();
                }
            }
        >
            {children()}
            {move || {
                let tooltip_id = tooltip_id_for_popup.clone();
                is_open.try_get().unwrap_or_default().then(|| {
                    view! {
                        <Portal>
                            <div
                                id=tooltip_id.clone()
                                class=move || {
                                    // Placement-specific classes drive the arrow direction and small
                                    // transform differences in CSS while the absolute coordinates come
                                    // from the shared layout helper.
                                    match state.layout.try_get().unwrap_or_default().placement {
                                        TooltipPlacement::Top => "birei-tooltip__popup birei-tooltip__popup--top",
                                        TooltipPlacement::Bottom => "birei-tooltip__popup birei-tooltip__popup--bottom",
                                        TooltipPlacement::Left => "birei-tooltip__popup birei-tooltip__popup--left",
                                        TooltipPlacement::Right => "birei-tooltip__popup birei-tooltip__popup--right",
                                    }
                                }
                                style=move || {
                                    let current = state.layout.try_get().unwrap_or_default();
                                    format!("left: {}px; top: {}px;", current.left, current.top)
                                }
                                node_ref=tooltip_ref
                                role="tooltip"
                            >
                                {move || content.try_get().unwrap_or_default()}
                            </div>
                        </Portal>
                    }
                })
            }}
        </span>
    }
}
