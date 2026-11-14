use std::borrow::Cow;

use crate::IcnName;

/// A typed option entry rendered by [`Select`](super::Select).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
    pub icon: Option<IcnName>,
    pub disabled: bool,
    /// Further lowercase search terms, such as associations of an icon, matched after label
    /// and value.
    pub keywords: Vec<Cow<'static, str>>,
}

impl SelectOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            icon: None,
            disabled: false,
            keywords: Vec::new(),
        }
    }

    pub fn icon(mut self, icon: impl Into<IcnName>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Adds search terms that also find this option, listed after label and value matches.
    /// Static lowercase terms are kept without copying them.
    pub fn keywords<I, S>(mut self, keywords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Cow<'static, str>>,
    {
        self.keywords
            .extend(keywords.into_iter().map(Into::into).map(|keyword| {
                if keyword.chars().any(char::is_uppercase) {
                    Cow::Owned(keyword.to_lowercase())
                } else {
                    keyword
                }
            }));
        self
    }
}
