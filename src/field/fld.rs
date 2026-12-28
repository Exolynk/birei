use leptos::prelude::*;

use crate::{Label, Tooltip};

/// Hover delay of the description in milliseconds.
const DESCRIPTION_DELAY_MS: i32 = 300;

/// Responsive label/control wrapper for composing existing form inputs.
#[component]
pub fn Field(
    /// Text shown in the left-side label.
    #[prop(into)]
    label: MaybeProp<String>,
    /// Existing control rendered to the right of, or below, the label.
    children: Children,
    /// Optional target control id for native label association.
    #[prop(optional, into)]
    for_id: Option<String>,
    /// Renders the required asterisk in the nested label.
    #[prop(optional)]
    required: bool,
    /// Forces the label above the control regardless of available width.
    #[prop(optional)]
    force_label_break: bool,
    /// Explanation shown in a tooltip of the label; a dotted line marks labels which have one.
    #[prop(optional, into)]
    description: MaybeProp<String>,
    /// Additional CSS class names applied to the root element.
    #[prop(optional, into)]
    class: Option<String>,
) -> impl IntoView {
    let mut classes = vec!["birei-field"];
    if force_label_break {
        classes.push("birei-field--label-break");
    }
    if let Some(class) = class.as_deref() {
        classes.push(class);
    }
    let label_view = move || {
        if let Some(for_id) = for_id.clone() {
            view! { <Label text=label for_id=for_id required=required /> }.into_any()
        } else {
            view! { <Label text=label required=required /> }.into_any()
        }
    };
    let description = Signal::derive(move || description.try_get().flatten().unwrap_or_default());
    let described = Memo::new(move |_| {
        description
            .try_with(|description| !description.trim().is_empty())
            .unwrap_or_default()
    });

    view! {
        <div class=classes.join(" ")>
            <div class="birei-field__layout">
                <div class="birei-field__label">
                    {move || {
                        if !described.try_get().unwrap_or_default() {
                            return label_view();
                        }
                        let label = label_view();
                        // The label is no tab stop, so forms keep one per control.
                        view! {
                            <Tooltip
                                content=description
                                delay_ms=DESCRIPTION_DELAY_MS
                                focusable=false
                                class="birei-field__described"
                            >
                                {label}
                            </Tooltip>
                        }
                        .into_any()
                    }}
                </div>
                <div class="birei-field__control">
                    {children()}
                </div>
            </div>
        </div>
    }
}
