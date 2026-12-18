use std::collections::{HashMap, HashSet};

use super::chart_types::{ChartData, ChartDatumKind, ChartType};
use super::chart_utils::{
    describe_arc, describe_full_circle, describe_full_ring, describe_ring_segment,
    CHART_VIEWBOX_HEIGHT, CHART_VIEWBOX_WIDTH,
};
use super::internal::{
    BarLayout, BarSegment, LegendEntry, LinePoint, LineSeries, PieLayout, SliceLayout,
};

pub(crate) fn build_bar_layout(data: Vec<ChartData>, y_max: Option<f64>) -> BarLayout {
    let curves = curve_titles(&data);
    let groups = ordered_groups(&data, &curves);
    let chart_left = 84.0;
    let chart_right = CHART_VIEWBOX_WIDTH - 28.0;
    let chart_top = 26.0;
    let chart_width = (chart_right - chart_left).max(1.0);
    let (x_label_angle, x_label_margin) = x_axis_label_layout(&groups, chart_width);
    let chart_bottom = CHART_VIEWBOX_HEIGHT - x_label_margin;
    let chart_height = (chart_bottom - chart_top).max(1.0);
    let category_count = groups.len().max(1) as f64;
    let step = chart_width / category_count;
    let slot_width = step * 0.6;
    let bar_width = slot_width.min(56.0);
    let group_offset = (step - bar_width) * 0.5;

    let stack_totals = groups
        .iter()
        .map(|group| {
            data.iter()
                .filter(|datum| datum.kind == ChartDatumKind::Bar)
                .filter(|datum| normalized_group(datum) == *group)
                .map(|datum| datum.value.max(0.0))
                .sum::<f64>()
        })
        .collect::<Vec<_>>();
    let line_max = data
        .iter()
        .filter(|datum| datum.kind == ChartDatumKind::Line)
        .map(|datum| datum.value.max(0.0))
        .fold(0.0_f64, f64::max);
    let derived_y_max = y_max.unwrap_or_else(|| {
        stack_totals
            .iter()
            .copied()
            .fold(line_max.max(1.0), f64::max)
            .max(1.0)
    });

    let legend = build_legend(&data);
    let bars = groups
        .iter()
        .enumerate()
        .flat_map(|(index, group)| {
            let x = chart_left + (index as f64 * step) + group_offset;
            let legend = &legend;
            let mut stacked_height = 0.0;

            data.iter()
                .filter(|datum| datum.kind == ChartDatumKind::Bar)
                .filter(|datum| normalized_group(datum) == *group)
                .enumerate()
                .map(move |(bar_index, datum)| {
                    let value = datum.value.max(0.0);
                    let height = chart_height * (value / derived_y_max).clamp(0.0, 1.0);
                    let y = chart_bottom - stacked_height - height;
                    stacked_height += height;

                    BarSegment {
                        key: format!("{group}-{}-{bar_index}", datum.title),
                        title: datum.title.clone(),
                        group: group.clone(),
                        color: series_color(datum, legend),
                        x,
                        y,
                        width: bar_width,
                        height,
                        value,
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();

    let y_of = |value: f64| chart_bottom - (chart_height * (value / derived_y_max).clamp(0.0, 1.0));
    let line_data = data
        .iter()
        .filter(|datum| datum.kind == ChartDatumKind::Line);

    let mut lines = Vec::new();
    for (index, datum) in line_data.clone().enumerate() {
        let title = datum.title.clone();
        let is_curve = is_curve_point(datum, &curves);
        if is_curve && lines.iter().any(|line: &LineSeries| line.key == title) {
            continue;
        }
        let color = series_color(datum, &legend);

        if !is_curve {
            let value = datum.value.max(0.0);
            let y = y_of(value);
            lines.push(LineSeries {
                key: format!("{title}-{index}"),
                title,
                color,
                path: format!("M {chart_left:.3} {y:.3} L {chart_right:.3} {y:.3}"),
                points: Vec::new(),
                level: Some(value),
            });
            continue;
        }

        let points = groups
            .iter()
            .enumerate()
            .filter_map(|(group_index, group)| {
                let value = line_data
                    .clone()
                    .filter(|datum| datum.title == title && datum.group.trim() == group)
                    .map(|datum| datum.value.max(0.0))
                    .reduce(|acc, next| acc + next)?;

                Some(LinePoint {
                    key: format!("{title}-{group_index}"),
                    title: title.clone(),
                    group: group.clone(),
                    color: color.clone(),
                    x: chart_left + (group_index as f64 * step) + (step * 0.5),
                    y: y_of(value),
                    value,
                })
            })
            .collect::<Vec<_>>();
        let path = points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let command = if index == 0 { "M" } else { "L" };
                format!("{command} {:.3} {:.3}", point.x, point.y)
            })
            .collect::<Vec<_>>()
            .join(" ");

        lines.push(LineSeries {
            key: title.clone(),
            title,
            color,
            path,
            points,
            level: None,
        });
    }

    let grid = (0..=4)
        .map(|index| {
            let ratio = index as f64 / 4.0;
            let y = chart_bottom - (chart_height * ratio);
            let value = derived_y_max * ratio;
            (y, format!("{value:.0}"))
        })
        .collect::<Vec<_>>();

    let x_labels = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            (
                chart_left + (index as f64 * step) + (step * 0.5),
                group.clone(),
            )
        })
        .collect::<Vec<_>>();

    BarLayout {
        bars,
        lines,
        legend,
        grid,
        x_labels,
        chart_left,
        chart_bottom,
        chart_right,
        x_label_angle,
    }
}

/// Selects a label angle and bottom margin from the available category width.
fn x_axis_label_layout(groups: &[String], chart_width: f64) -> (f64, f64) {
    const HORIZONTAL_MARGIN: f64 = 56.0;
    const DIAGONAL_MARGIN: f64 = 116.0;
    const MIN_PLOT_HEIGHT: f64 = 80.0;
    const LABEL_BASELINE_OFFSET: f64 = 24.0;
    const ESTIMATED_CHARACTER_WIDTH: f64 = 8.0;
    const ROTATED_WIDTH_FACTOR: f64 = std::f64::consts::FRAC_1_SQRT_2;

    let category_count = groups.len().max(1) as f64;
    let category_width = chart_width / category_count;
    let widest_label = groups
        .iter()
        .map(|group| group.chars().count() as f64 * ESTIMATED_CHARACTER_WIDTH)
        .fold(0.0, f64::max);
    let available_width = category_width * 0.9;

    if widest_label <= available_width {
        return (0.0, HORIZONTAL_MARGIN);
    }
    if widest_label * ROTATED_WIDTH_FACTOR <= available_width {
        return (-45.0, DIAGONAL_MARGIN);
    }

    let maximum_margin = CHART_VIEWBOX_HEIGHT - 26.0 - MIN_PLOT_HEIGHT;
    let vertical_margin = (widest_label + LABEL_BASELINE_OFFSET)
        .max(DIAGONAL_MARGIN)
        .min(maximum_margin);
    (-90.0, vertical_margin)
}

pub(crate) fn build_pie_layout(data: Vec<ChartData>, chart_type: ChartType) -> PieLayout {
    let slices = data
        .into_iter()
        .filter(|datum| datum.kind != ChartDatumKind::Line)
        .filter(|datum| datum.value > 0.0)
        .collect::<Vec<_>>();
    let total = slices
        .iter()
        .map(|datum| datum.value.max(0.0))
        .sum::<f64>()
        .max(1.0);
    let cx = 180.0;
    let cy = 180.0;
    let outer_radius = 124.0;
    let explicit_groups = ordered_explicit_groups(&slices);
    let slices = if matches!(chart_type, ChartType::Pie | ChartType::Doughnut)
        && !explicit_groups.is_empty()
    {
        let groups = explicit_groups;
        let ring_count = groups.len().max(1);
        let center_hole = match chart_type {
            ChartType::Doughnut if ring_count > 1 => 40.0,
            ChartType::Doughnut => 70.0,
            ChartType::Pie => 0.0,
            ChartType::Bar => 0.0,
        };
        let ring_gap = if ring_count > 1 { 6.0 } else { 0.0 };
        let band_width = ((outer_radius - center_hole)
            - (ring_gap * (ring_count.saturating_sub(1) as f64)))
            / ring_count as f64;
        let mut slice_index = 0usize;

        groups
            .into_iter()
            .enumerate()
            .flat_map(|(group_index, group)| {
                let group_items = slices
                    .iter()
                    .filter(|datum| normalized_group(datum) == group)
                    .cloned()
                    .collect::<Vec<_>>();
                let group_total = group_items
                    .iter()
                    .map(|datum| datum.value.max(0.0))
                    .sum::<f64>()
                    .max(1.0);
                let outer = outer_radius - (group_index as f64 * (band_width + ring_gap));
                let inner = outer - band_width;
                let mut angle = -90.0;

                group_items.into_iter().map(move |datum| {
                    let sweep = 360.0 * (datum.value / group_total);
                    let start_angle = angle;
                    let end_angle = angle + sweep;
                    angle = end_angle;

                    let path = if inner <= 0.001 && sweep >= 359.999 {
                        describe_full_circle(cx, cy, outer)
                    } else if inner <= 0.001 {
                        let arc = describe_arc(cx, cy, outer, start_angle, end_angle);
                        format!("{arc} L {cx:.3} {cy:.3} Z")
                    } else if sweep >= 359.999 {
                        describe_full_ring(cx, cy, outer, inner)
                    } else {
                        describe_ring_segment(cx, cy, outer, inner, start_angle, end_angle)
                    };

                    let current_index = slice_index;
                    slice_index += 1;

                    SliceLayout {
                        key: format!("slice-{current_index}-{}", datum.title),
                        title: datum.title.clone(),
                        color: resolve_color(
                            datum.color.as_deref(),
                            datum.title.as_str(),
                            current_index,
                        ),
                        value: datum.value,
                        percentage: (datum.value / total) * 100.0,
                        path,
                        group: datum.group,
                    }
                })
            })
            .collect::<Vec<_>>()
    } else {
        let mut angle = -90.0;
        let inner_radius = if chart_type == ChartType::Doughnut {
            70.0
        } else {
            0.0
        };

        slices
            .into_iter()
            .enumerate()
            .map(|(index, datum)| {
                let sweep = 360.0 * (datum.value / total);
                let start_angle = angle;
                let end_angle = angle + sweep;
                angle = end_angle;

                let path = if chart_type == ChartType::Doughnut && sweep >= 359.999 {
                    describe_full_ring(cx, cy, outer_radius, inner_radius)
                } else if chart_type == ChartType::Doughnut {
                    describe_ring_segment(
                        cx,
                        cy,
                        outer_radius,
                        inner_radius,
                        start_angle,
                        end_angle,
                    )
                } else if sweep >= 359.999 {
                    describe_full_circle(cx, cy, outer_radius)
                } else {
                    let arc = describe_arc(cx, cy, outer_radius, start_angle, end_angle);
                    format!("{arc} L {cx:.3} {cy:.3} Z")
                };

                SliceLayout {
                    key: format!("slice-{index}-{}", datum.title),
                    title: datum.title.clone(),
                    color: resolve_color(datum.color.as_deref(), datum.title.as_str(), index),
                    value: datum.value,
                    percentage: (datum.value / total) * 100.0,
                    path,
                    group: datum.group,
                }
            })
            .collect::<Vec<_>>()
    };

    let legend = slices
        .iter()
        .map(|slice| LegendEntry {
            key: slice.key.clone(),
            label: slice.title.clone(),
            color: slice.color.clone(),
            kind: ChartDatumKind::Bar,
        })
        .collect::<Vec<_>>();

    PieLayout {
        slices,
        legend,
        total,
    }
}

pub(crate) fn resolve_color(explicit: Option<&str>, title: &str, offset: usize) -> String {
    explicit.map(str::to_owned).unwrap_or_else(|| {
        palette_color(title.bytes().fold(offset, |acc, byte| acc + byte as usize)).to_string()
    })
}

/// Returns the explicit color of a bar or line datum, or else the color of its legend entry.
fn series_color(datum: &ChartData, legend: &[LegendEntry]) -> String {
    datum.color.clone().unwrap_or_else(|| {
        legend
            .iter()
            .find(|entry| entry.kind == datum.kind && entry.label == datum.title)
            .map(|entry| entry.color.clone())
            .unwrap_or_else(|| resolve_color(None, &datum.title, 0))
    })
}

fn build_legend(data: &[ChartData]) -> Vec<LegendEntry> {
    let mut seen = HashMap::<(String, ChartDatumKind), usize>::new();
    let mut legend = Vec::new();

    for datum in data {
        let key = (datum.title.clone(), datum.kind);
        if seen.contains_key(&key) {
            continue;
        }

        let index = legend.len();
        seen.insert(key, index);
        legend.push(LegendEntry {
            key: format!(
                "{}-{}",
                datum.title,
                if datum.kind == ChartDatumKind::Line {
                    "line"
                } else {
                    "bar"
                }
            ),
            label: datum.title.clone(),
            color: resolve_color(datum.color.as_deref(), datum.title.as_str(), index),
            kind: datum.kind,
        });
    }

    legend
}

/// Returns the x-axis groups in the order of the data. Horizontal lines have no own group.
fn ordered_groups(data: &[ChartData], curves: &HashSet<String>) -> Vec<String> {
    let mut seen = HashSet::new();

    data.iter()
        .filter(|datum| datum.kind == ChartDatumKind::Bar || is_curve_point(datum, curves))
        .map(normalized_group)
        .filter(|group| seen.insert(group.clone()))
        .collect()
}

fn ordered_explicit_groups(data: &[ChartData]) -> Vec<String> {
    let mut seen = HashMap::<String, usize>::new();
    let mut groups = Vec::new();

    for datum in data {
        let group = datum.group.trim();
        if group.is_empty() {
            continue;
        }

        let group = group.to_string();
        if seen.contains_key(&group) {
            continue;
        }

        seen.insert(group.clone(), groups.len());
        groups.push(group);
    }

    groups
}

/// Returns the titles of all lines with values in several groups, which are drawn as a curve.
fn curve_titles(data: &[ChartData]) -> HashSet<String> {
    let mut first_groups = HashMap::new();
    let mut curves = HashSet::new();

    for datum in data
        .iter()
        .filter(|datum| datum.kind == ChartDatumKind::Line && !datum.group.trim().is_empty())
    {
        let group = datum.group.trim();
        if *first_groups.entry(&datum.title).or_insert(group) != group {
            curves.insert(datum.title.clone());
        }
    }

    curves
}

/// Returns whether a line datum is a point of a curve. Other lines are drawn horizontally.
fn is_curve_point(datum: &ChartData, curves: &HashSet<String>) -> bool {
    datum.kind == ChartDatumKind::Line
        && !datum.group.trim().is_empty()
        && curves.contains(&datum.title)
}

fn normalized_group(datum: &ChartData) -> String {
    let trimmed = datum.group.trim();
    if trimmed.is_empty() {
        datum.title.clone()
    } else {
        trimmed.to_string()
    }
}

/// Picks a theme chart color for series without an explicit color.
fn palette_color(index: usize) -> &'static str {
    const COLORS: [&str; 12] = [
        "var(--birei-chart-1)",
        "var(--birei-chart-2)",
        "var(--birei-chart-3)",
        "var(--birei-chart-4)",
        "var(--birei-chart-5)",
        "var(--birei-chart-6)",
        "var(--birei-chart-7)",
        "var(--birei-chart-8)",
        "var(--birei-chart-9)",
        "var(--birei-chart-10)",
        "var(--birei-chart-11)",
        "var(--birei-chart-12)",
    ];

    COLORS[index % COLORS.len()]
}

#[cfg(test)]
mod tests {
    use super::{build_bar_layout, x_axis_label_layout};
    use crate::{ChartData, ChartDatumKind};

    /// A line without a group spans the whole chart and adds no column.
    #[test]
    fn draws_ungrouped_lines_horizontally() {
        let layout = build_bar_layout(
            vec![
                ChartData::new("Users", 20.0),
                ChartData::new("Target", 50.0).line(),
                ChartData::new("Target", 25.0).line(),
            ],
            None,
        );

        assert_eq!(layout.x_labels.len(), 1);
        assert_eq!(layout.lines.len(), 2);
        assert_ne!(layout.lines[0].key, layout.lines[1].key);
        assert_eq!(layout.lines[0].level, Some(50.0));
        assert_eq!(layout.lines[1].level, Some(25.0));
        assert!(layout.lines[0].points.is_empty());
        // the highest line reaches the top of the axis
        assert_eq!(layout.lines[0].path, "M 84.000 26.000 L 972.000 26.000");
    }

    /// A line with a single group would only be a point, so it is horizontal as well.
    #[test]
    fn draws_single_values_horizontally() {
        let layout = build_bar_layout(
            vec![
                ChartData::new("Users", 20.0).group("Jan"),
                ChartData::new("Target", 10.0).group("Limit").line(),
            ],
            None,
        );

        assert_eq!(layout.x_labels.len(), 1);
        assert_eq!(layout.lines[0].level, Some(10.0));
    }

    /// Values in several groups form one curve through these groups.
    #[test]
    fn connects_grouped_lines() {
        let layout = build_bar_layout(
            vec![
                ChartData::new("Users", 20.0).group("Jan"),
                ChartData::new("Forecast", 10.0).group("Jan").line(),
                ChartData::new("Forecast", 30.0).group("Feb").line(),
            ],
            None,
        );

        assert_eq!(layout.x_labels.len(), 2);
        assert_eq!(layout.lines.len(), 1);
        assert_eq!(layout.lines[0].level, None);
        let values = layout.lines[0].points.iter().map(|point| point.value);
        assert_eq!(values.collect::<Vec<_>>(), [10.0, 30.0]);
    }

    /// Bars have the color of their legend entry, in every group and position of the stack.
    #[test]
    fn matches_bar_and_legend_color() {
        let layout = build_bar_layout(
            vec![
                ChartData::new("Lost", 20.0).group("2022"),
                ChartData::new("Won", 10.0).group("2022"),
                ChartData::new("Won", 15.0).group("2023"),
                ChartData::new("Open", 5.0).group("2023").color("#ff0000"),
            ],
            None,
        );

        assert_eq!(layout.bars.len(), 4);
        for bar in &layout.bars {
            let entry = layout.legend.iter().find(|entry| entry.label == bar.title);
            assert_eq!(entry.map(|entry| &entry.color), Some(&bar.color));
        }
        assert_eq!(layout.bars[3].color, "#ff0000");
    }

    /// Lines have the color of their legend entry, also without an explicit color.
    #[test]
    fn matches_line_and_legend_color() {
        let layout = build_bar_layout(
            vec![
                ChartData::new("Users", 20.0),
                ChartData::new("Target", 10.0).line(),
                ChartData::new("Limit", 15.0).color("#ff0000").line(),
            ],
            None,
        );

        let legend = layout
            .legend
            .iter()
            .filter(|entry| entry.kind == ChartDatumKind::Line)
            .map(|entry| &entry.color);
        assert!(legend.eq(layout.lines.iter().map(|line| &line.color)));
        assert_eq!(layout.lines[1].color, "#ff0000");
    }

    #[test]
    fn keeps_short_labels_horizontal() {
        let groups = vec!["Jan".to_string(), "Feb".to_string(), "Mar".to_string()];

        assert_eq!(x_axis_label_layout(&groups, 888.0).0, 0.0);
    }

    #[test]
    fn rotates_crowded_labels_diagonally() {
        let groups = (1..=12)
            .map(|category| format!("Category {category}"))
            .collect::<Vec<_>>();

        assert_eq!(x_axis_label_layout(&groups, 888.0).0, -45.0);
    }

    #[test]
    fn rotates_dense_labels_vertically() {
        let groups = (1..=24)
            .map(|category| format!("Category {category}"))
            .collect::<Vec<_>>();

        assert_eq!(x_axis_label_layout(&groups, 888.0).0, -90.0);
    }
}
