use pwt::{
    props::WidgetBuilder,
    widget::canvas::{Path, SvgLength, Text},
};
use yew::Html;

use super::graph_space::{CoordinateRange, GraphSpace};

/// Approximate width of a character of the label font (digits, colons and dashes), used to keep
/// the time labels inside the graph.
const LABEL_CHAR_WIDTH: f64 = 8.0;

/// Holds the coordinates and path for the rrd grid and labels, so we don't have to recalculate
/// them too often
pub(crate) struct RrdGrid {
    x_points: XPoints,
    y_points: YPoints,
    grid_path: String,

    x0: f64,
    y0: f64,
    width: f64,
}

pub type XPoints = Vec<(f64, i64)>;
pub type YPoints = Vec<(f64, f64)>;

impl RrdGrid {
    /// Calculates the correct points for the grid and labels with help from [`GraphSpace`]
    pub fn new(graph_space: &GraphSpace) -> Self {
        let (x_points, y_points) = Self::calculate_grid_points(graph_space);
        let grid_path = Self::create_svg_path(&x_points, &y_points, graph_space);

        let (x0, _) = graph_space.get_x_range(CoordinateRange::OutsideBorder);
        let (y0, _) = graph_space.get_y_range(CoordinateRange::OutsideBorder);

        Self {
            x_points,
            y_points,
            grid_path,
            x0,
            y0,
            width: graph_space.get_width() as f64,
        }
    }

    /// returns a [`Path`] object for the RRD grid
    pub fn to_path(&self) -> Path {
        Path::new().class("pwt-rrd-grid").d(self.grid_path.clone())
    }

    /// Returns a list of labels (using a [`Text`] component) for the values (y axis) and points in time (x axis)
    pub fn to_label_list<R, T>(&self, render_value: R, format_time: T) -> (Vec<Html>, Vec<Html>)
    where
        R: Fn(f64) -> String,
        T: Fn(i64) -> (String, String),
    {
        let mut value_labels: Vec<Html> = Vec::new();
        let mut time_labels: Vec<Html> = Vec::new();

        for (y, v) in &self.y_points {
            let label = render_value(*v);
            value_labels.push(
                Text::new(label)
                    .class("pwt-rrd-label-text")
                    .position(self.x0 as f32, *y as f32)
                    .dy(SvgLength::Px(4.0))
                    .dx(SvgLength::Px(-4.0))
                    .attribute("text-anchor", "end")
                    .into(),
            );
        }

        // Center every label on its tick, and omit any edge label that would extend past the graph
        // instead of shifting it inward into its neighbor.
        let fits = |x: f64, text: &str| {
            let half = text.chars().count() as f64 * LABEL_CHAR_WIDTH / 2.0;
            x - half >= 0.0 && x + half <= self.width
        };
        let overlaps = |(x1, a): (f64, &str), (x2, b): (f64, &str)| {
            let half_widths = (a.chars().count() + b.chars().count()) as f64 * LABEL_CHAR_WIDTH;
            (x2 - x1).abs() < half_widths / 2.0
        };
        // (x, date, whether the date starts at this tick rather than before the graph)
        let mut dates: Vec<(f64, String, bool)> = Vec::new();
        let mut last_date = String::new();
        let mut previous_tick_date: Option<String> = None;
        for (x, t) in self.x_points.iter() {
            let (time, date) = format_time(*t);
            let day_starts_here = previous_tick_date
                .as_ref()
                .is_some_and(|prev| *prev != date);
            previous_tick_date = Some(date.clone());

            if fits(*x, &time) {
                time_labels.push(
                    Text::new(time)
                        .class("pwt-rrd-label-text")
                        .position(*x as f32, self.y0 as f32)
                        .dy(SvgLength::Px(10.0))
                        .attribute("text-anchor", "middle")
                        .into(),
                );
            }

            if date != last_date && fits(*x, &date) {
                match dates.last() {
                    Some((prev_x, prev, prev_starts)) if overlaps((*prev_x, prev), (*x, &date)) => {
                        // The date at the first tick does not mark a day change, give way to one.
                        if !prev_starts && day_starts_here {
                            dates.pop();
                        } else {
                            continue;
                        }
                    }
                    _ => {}
                }
                dates.push((*x, date.clone(), day_starts_here));
                last_date = date;
            }
        }
        for (x, date, _) in dates {
            time_labels.push(
                Text::new(date)
                    .class("pwt-rrd-label-text")
                    .position(x as f32, self.y0 as f32)
                    .dy(SvgLength::Px(10.0 + 16.0))
                    .attribute("text-anchor", "middle")
                    .into(),
            );
        }

        (value_labels, time_labels)
    }

    // maps the coordinates of the grid points from data space to svg space
    fn calculate_grid_points(graph_space: &GraphSpace) -> (XPoints, YPoints) {
        let mut x_points = Vec::new();
        let mut y_points = Vec::new();

        let parameters = &graph_space.graph_data;

        let mut v = parameters.data_min;
        if parameters.data_range > 0.0 {
            while v <= parameters.data_max {
                let y = graph_space.compute_y(v);
                y_points.push((y, v));
                v += parameters.data_interval;
            }
        }

        let mut t = parameters.start_time;

        if parameters.time_range > 0 {
            while t <= parameters.time_max {
                let x = graph_space.compute_x(t);
                x_points.push((x, t));
                t += parameters.time_interval;
            }
        }
        (x_points, y_points)
    }

    // creates the svg path for the grid lines
    fn create_svg_path(
        x_points: &[(f64, i64)],
        y_points: &[(f64, f64)],
        graph_space: &GraphSpace,
    ) -> String {
        let mut grid_path = String::new();

        let (x0, x1) = graph_space.get_x_range(CoordinateRange::OutsideBorder);
        let (y0, y1) = graph_space.get_y_range(CoordinateRange::OutsideBorder);

        for (y, _) in y_points {
            grid_path.push_str(&format!("M {:.1} {:.1} L {:.1} {:.1}", x0, y, x1, y));
        }

        for (x, _) in x_points {
            grid_path.push_str(&format!("M {:.1} {:.1} L {:.1} {:.1}", x, y0, x, y1));
        }

        grid_path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attribute<'a>(label: &'a Html, name: &str) -> &'a str {
        let Html::VTag(tag) = label else {
            panic!("expected an SVG text element");
        };
        tag.attributes
            .iter()
            .find_map(|(key, value)| (key == name).then_some(value))
            .unwrap()
    }

    #[test]
    fn time_labels_are_centered_and_stay_inside_the_graph() {
        for (width, times) in [(320, [0, 360]), (800, [0, 360]), (800, [1, 359])] {
            let mut space = GraphSpace::default();
            space.set_width(width);
            space.update(&times, &[], true, false);
            let grid = RrdGrid::new(&space);
            let (_, labels) =
                grid.to_label_list(|v| v.to_string(), |t| (format!("{t}"), format!("date {t}")));

            assert!(grid.x_points.len() > 2);
            let tick_xs: Vec<String> = grid
                .x_points
                .iter()
                .map(|(x, time)| {
                    assert_eq!(*x, space.compute_x(*time));
                    SvgLength::from(*x).to_string()
                })
                .collect();
            for label in &labels {
                assert_eq!(attribute(label, "text-anchor"), "middle");
                assert!(tick_xs.iter().any(|x| x == attribute(label, "x")));
            }
            // the ticks between the edges always get their time labels
            let times = labels.len() - date_labels(&labels).len();
            assert!(times >= grid.x_points.len() - 2);
        }
    }

    #[test]
    fn a_label_that_would_leave_the_graph_is_left_out() {
        let mut space = GraphSpace::default();
        space.set_width(800);
        space.update(&[0, 360], &[], true, false);
        let grid = RrdGrid::new(&space);
        let (last_x, _) = *grid.x_points.last().unwrap();
        assert!(last_x + 4.0 * LABEL_CHAR_WIDTH > 800.0);

        let (_, labels) = grid.to_label_list(
            |v| v.to_string(),
            |t| (format!("time {t}"), format!("date {t}")),
        );
        let last = SvgLength::from(last_x).to_string();
        assert!(labels.iter().all(|label| attribute(label, "x") != last));
        assert_eq!(labels.len(), (grid.x_points.len() - 1) * 2);
    }

    fn date_labels(labels: &[Html]) -> Vec<&str> {
        labels
            .iter()
            .filter(|label| attribute(label, "dy") != SvgLength::Px(10.0).to_string())
            .map(|label| attribute(label, "x"))
            .collect()
    }

    #[test]
    fn a_day_change_replaces_an_overlapping_date_at_the_first_tick() {
        let mut space = GraphSpace::default();
        space.set_width(320);
        space.update(&[0, 360], &[], true, false);
        let grid = RrdGrid::new(&space);
        let (x1, day_change) = grid.x_points[1];
        assert!(x1 - grid.x_points[0].0 < 10.0 * LABEL_CHAR_WIDTH);

        let date = |t: i64| {
            if t < day_change {
                "2026-11-29"
            } else {
                "2026-11-30"
            }
        };
        let (_, labels) =
            grid.to_label_list(|v| v.to_string(), |t| (String::new(), date(t).into()));
        assert_eq!(date_labels(&labels), [SvgLength::from(x1).to_string()]);
    }

    #[test]
    fn overlapping_day_changes_keep_the_earlier_date() {
        let mut space = GraphSpace::default();
        space.set_width(320);
        space.update(&[0, 360], &[], true, false);
        let grid = RrdGrid::new(&space);
        let xs: Vec<String> = grid
            .x_points
            .iter()
            .map(|(x, _)| SvgLength::from(*x).to_string())
            .collect();

        // every tick starts a new day
        let (_, labels) = grid.to_label_list(
            |v| v.to_string(),
            |t| (String::new(), format!("day {t:06}")),
        );
        let dates = date_labels(&labels);
        assert_eq!(dates.first().copied(), xs.get(1).map(String::as_str));
        assert!(dates.len() < xs.len() - 1);
        let width = "day 000000".len() as f64 * LABEL_CHAR_WIDTH;
        let positions: Vec<f64> = dates
            .iter()
            .map(|x| x.trim_end_matches("px").parse().unwrap())
            .collect();
        assert!(positions.windows(2).all(|pair| pair[1] - pair[0] >= width));
    }

    #[test]
    fn empty_time_range_has_no_labels() {
        for times in [&[][..], &[42][..]] {
            let mut space = GraphSpace::default();
            space.set_width(800);
            space.update(times, &[], true, false);
            let grid = RrdGrid::new(&space);
            let (_, labels) = grid.to_label_list(|v| v.to_string(), |_| unreachable!());
            assert!(labels.is_empty());
        }
    }
}
