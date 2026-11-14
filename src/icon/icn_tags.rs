use super::icn_names::{ICON_NAMES, ICON_TAGS, ICON_TAG_WORDS};

/// Returns the Lucide search associations of the icon at `index` of `ICON_NAMES`, such as
/// `alphabet` or `font size` for `a-arrow-down`.
pub fn icon_tags(index: usize) -> impl Iterator<Item = &'static str> {
    ICON_TAGS
        .get(index)
        .into_iter()
        .flat_map(|tags| tags.iter())
        .filter_map(|word| ICON_TAG_WORDS.get(usize::from(*word)).copied())
}

/// Returns the indexes of the icons of `ICON_NAMES` that match `query`, best matches first.
///
/// Every word of the query must occur in the icon's name or in one of its associations. Icons
/// whose name matches come before icons that match only through their associations. An empty
/// query returns every icon in its original order.
pub fn search_icons(query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let words = query.split_whitespace().collect::<Vec<_>>();
    let mut matches = ICON_NAMES
        .iter()
        .enumerate()
        .filter_map(|(index, name)| Some((match_rank(index, name, &query, &words)?, index)))
        .collect::<Vec<_>>();
    matches.sort_by_key(|(rank, index)| (*rank, *index));
    matches.into_iter().map(|(_, index)| index).collect()
}

/// Ranks how well the icon matches: 0 for its exact name, 1 for a name that starts with the
/// query, 2 for a name that contains it, and 3 when only its associations match.
fn match_rank(index: usize, name: &str, query: &str, words: &[&str]) -> Option<u8> {
    if words.is_empty() {
        return Some(0);
    }
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    if name.contains(query) {
        return Some(2);
    }
    let matches_word =
        |word: &str| name.contains(word) || icon_tags(index).any(|tag| tag.contains(word));
    words.iter().all(|word| matches_word(word)).then_some(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon::icn_names::{ALERT_CIRCLE, A_ARROW_DOWN, CIRCLE_ALERT};

    /// Icons carry the associations of Lucide, and aliases those of the icon they alias.
    #[test]
    fn icons_have_their_associations() {
        assert!(icon_tags(A_ARROW_DOWN).any(|tag| tag == "font size"));
        assert_eq!(
            icon_tags(ALERT_CIRCLE).collect::<Vec<_>>(),
            icon_tags(CIRCLE_ALERT).collect::<Vec<_>>()
        );
        assert!(icon_tags(CIRCLE_ALERT).next().is_some());
    }

    /// Name matches come first, and associations find icons whose name does not match.
    #[test]
    fn search_ranks_names_before_associations() {
        let results = search_icons("alarm");
        assert_eq!(ICON_NAMES[results[0]], "alarm-check");
        let results = search_icons("font size");
        assert!(results.contains(&A_ARROW_DOWN));
        assert_eq!(search_icons("").len(), ICON_NAMES.len());
        assert!(search_icons("no icon has this association").is_empty());
    }
}
