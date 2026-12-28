use quick_xml::events::BytesStart;

use crate::drawing::read_text;
use crate::{Category, Chart, Series, SeriesKind, Warning, XmlEvent, XmlReader, attribute};

impl Chart {
    /// Reads the content of the root element that `reader` has just entered. `left` is how many series,
    /// values and categories may still be read. Returns `false` when the chart has more.
    pub fn read(reader: &mut XmlReader, left: &mut usize) -> Result<(Self, bool), Warning> {
        let mut chart = Self::default();
        let mut budget = Budget {
            left,
            is_complete: true,
            shared: None,
        };
        for_each_child(reader, |reader, element| {
            if element.local_name().as_ref() != "chart" {
                return reader.skip_element();
            }
            for_each_child(reader, |reader, element| {
                match element.local_name().as_ref() {
                    "title" => chart.title = read_title(reader)?,
                    "plotArea" => for_each_child(reader, |reader, element| {
                        match series_kind(element.local_name().as_ref()) {
                            Some(kind) => chart.read_plot(reader, kind, &mut budget),
                            None => reader.skip_element(),
                        }
                    })?,
                    _ => reader.skip_element()?,
                }
                Ok(())
            })
        })?;
        Ok((chart, budget.is_complete))
    }

    fn read_plot(
        &mut self,
        reader: &mut XmlReader,
        kind: SeriesKind,
        budget: &mut Budget,
    ) -> Result<(), Warning> {
        let before = self.series.len();
        let mut is_horizontal = false;
        for_each_child(reader, |reader, element| {
            match element.local_name().as_ref() {
                "barDir" => {
                    is_horizontal = attribute(&element, "val").as_deref() == Some("bar");
                    reader.skip_element()
                }
                "ser" if budget.take(1) == 1 => self.read_series(reader, kind, budget),
                _ => reader.skip_element(),
            }
        })?;
        if is_horizontal {
            for series in self.series.iter_mut().skip(before) {
                series.kind = SeriesKind::Bar;
            }
        }
        Ok(())
    }

    fn read_series(
        &mut self,
        reader: &mut XmlReader,
        kind: SeriesKind,
        budget: &mut Budget,
    ) -> Result<(), Warning> {
        let mut series = Series {
            kind,
            name: None,
            categories: Vec::new(),
            category_format: None,
            x: Vec::new(),
            x_format: None,
            values: Vec::new(),
            format: None,
            sizes: Vec::new(),
        };
        for_each_child(reader, |reader, element| {
            match element.local_name().as_ref() {
                "tx" => series.name = List::read(reader)?.into_text(),
                "cat" => {
                    let list = List::read(reader)?;
                    let format = list.format.clone();
                    if budget.shared.is_none() && list.length() > 0 {
                        budget.shared = Some(list.clone());
                        self.categories = list.into_categories(budget);
                        self.category_format = format;
                    // Compared as written, because the full list can be far longer than its XML.
                    } else if budget.shared.as_ref() != Some(&list) {
                        series.categories = list.into_categories(budget);
                        series.category_format = format;
                    }
                }
                "xVal" => {
                    let list = List::read(reader)?;
                    series.x_format = list.format.clone();
                    series.x = list.into_categories(budget);
                }
                "val" | "yVal" => {
                    let list = List::read(reader)?;
                    series.format = list.format.clone();
                    series.values = list.into_numbers(budget);
                }
                "bubbleSize" => series.sizes = List::read(reader)?.into_numbers(budget),
                _ => reader.skip_element()?,
            }
            Ok(())
        })?;
        self.series.push(series);
        Ok(())
    }
}

struct Budget<'a> {
    left: &'a mut usize,
    is_complete: bool,
    /// The categories of the chart, as written in the file.
    shared: Option<List>,
}

impl Budget<'_> {
    /// Returns how much of `wanted` there is.
    fn take(&mut self, wanted: usize) -> usize {
        let taken = wanted.min(*self.left);
        self.is_complete &= taken == wanted;
        *self.left -= taken;
        taken
    }
}

/// A list of values as it is in the file: only the points that exist, each with its position.
#[derive(Clone, Default, PartialEq)]
struct List {
    /// More than one for nested categories, starting with the inner one.
    levels: Vec<Vec<(usize, String)>>,
    /// As the file says, so it can be too small or far too large.
    count: usize,
    format: Option<String>,
    is_numeric: bool,
}

impl List {
    /// Reads up to the end of the element that `reader` has just entered.
    fn read(reader: &mut XmlReader) -> Result<Self, Warning> {
        let mut list = Self::default();
        let mut depth = 0;
        while let Some(event) = reader.next_event()? {
            let element = match event {
                XmlEvent::Start(element) => element,
                XmlEvent::End if depth == 0 => break,
                XmlEvent::End => {
                    depth -= 1;
                    continue;
                }
                XmlEvent::Text(_) => continue,
            };
            match element.local_name().as_ref() {
                "strRef" | "numRef" | "multiLvlStrRef" | "strCache" | "strLit"
                | "multiLvlStrCache" => depth += 1,
                "numCache" | "numLit" => {
                    list.is_numeric = true;
                    depth += 1;
                }
                "lvl" => {
                    list.levels.push(Vec::new());
                    depth += 1;
                }
                "ptCount" => {
                    let count = attribute(&element, "val").and_then(|count| count.parse().ok());
                    list.count = count.unwrap_or(0);
                    reader.skip_element()?;
                }
                "formatCode" => {
                    let format = read_content(reader)?;
                    list.format = (!matches!(&*format, "" | "General")).then_some(format);
                }
                "pt" => {
                    let index = attribute(&element, "idx").and_then(|index| index.parse().ok());
                    let mut value = String::new();
                    for_each_child(reader, |reader, element| {
                        match element.local_name().as_ref() {
                            "v" => value = read_content(reader)?,
                            _ => reader.skip_element()?,
                        }
                        Ok(())
                    })?;
                    if let Some(index) = index {
                        list.push(index, value);
                    }
                }
                // A name can be written without a list.
                "v" => {
                    let value = read_content(reader)?;
                    list.push(0, value);
                }
                _ => reader.skip_element()?,
            }
        }
        Ok(list)
    }

    fn push(&mut self, index: usize, value: String) {
        match self.levels.last_mut() {
            Some(level) => level.push((index, value)),
            None => self.levels.push(vec![(index, value)]),
        }
    }

    /// The text of a name, which can come from several cells.
    fn into_text(self) -> Option<String> {
        let texts: Vec<_> = self
            .levels
            .into_iter()
            .flatten()
            .map(|(_, text)| text)
            .collect();
        let text = texts.join(" ");
        (!text.trim().is_empty()).then_some(text)
    }

    fn length(&self) -> usize {
        let indices = self.levels.iter().flatten().map(|(index, _)| *index);
        let last = indices.max().map_or(0, |index| index.saturating_add(1));
        self.count.max(last)
    }

    /// How many positions fit into the budget, for all levels.
    fn take_length(&self, budget: &mut Budget) -> usize {
        let levels = self.levels.len().max(1);
        budget.take(self.length().saturating_mul(levels)) / levels
    }

    fn into_numbers(self, budget: &mut Budget) -> Vec<Option<f64>> {
        let length = self.take_length(budget);
        let points = self.levels.into_iter().flatten();
        fill(length, points.map(|(index, text)| (index, parse(&text))))
    }

    fn into_categories(self, budget: &mut Budget) -> Vec<Option<Category>> {
        let length = self.take_length(budget);
        if self.levels.len() < 2 {
            let points = self.levels.into_iter().flatten();
            return fill(
                length,
                points.map(|(index, text)| match self.is_numeric {
                    true => (index, parse(&text).map(Category::Number)),
                    false => (index, Some(Category::Text(text))),
                }),
            );
        }
        let mut categories = vec![Vec::new(); length];
        for (depth, level) in self.levels.into_iter().enumerate().rev() {
            let labels = fill(
                length,
                level.into_iter().map(|(index, text)| (index, Some(text))),
            );
            let mut current = None;
            for (category, label) in categories.iter_mut().zip(labels) {
                if depth == 0 {
                    category.push(label);
                    continue;
                }
                // An outer label holds until the next one.
                current = label.or(current);
                // Many copies of a long label could take unlimited memory.
                let size = current.as_ref().map_or(0, String::len) / 32;
                let fits = budget.take(size) == size;
                category.push(if fits { current.clone() } else { None });
            }
        }
        categories
            .into_iter()
            .map(|levels| Some(Category::Levels(levels)))
            .collect()
    }
}

fn fill<T: Clone>(
    length: usize,
    points: impl Iterator<Item = (usize, Option<T>)>,
) -> Vec<Option<T>> {
    let mut list = vec![None; length];
    for (index, value) in points {
        if let Some(place) = list.get_mut(index) {
            *place = value;
        }
    }
    list
}

/// `None` for errors such as `#N/A`.
fn parse(text: &str) -> Option<f64> {
    text.trim()
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite())
}

fn read_title(reader: &mut XmlReader) -> Result<Option<String>, Warning> {
    let mut title = None;
    for_each_child(reader, |reader, element| {
        if element.local_name().as_ref() != "tx" {
            return reader.skip_element();
        }
        for_each_child(reader, |reader, element| {
            match element.local_name().as_ref() {
                "rich" => title = Some(read_text(reader)?.0),
                "strRef" => title = List::read(reader)?.into_text(),
                _ => reader.skip_element()?,
            }
            Ok(())
        })
    })?;
    Ok(title.filter(|title| !title.trim().is_empty()))
}

fn series_kind(plot: &str) -> Option<SeriesKind> {
    Some(match plot {
        "barChart" | "bar3DChart" => SeriesKind::Column,
        "lineChart" | "line3DChart" => SeriesKind::Line,
        "areaChart" | "area3DChart" => SeriesKind::Area,
        "pieChart" | "pie3DChart" | "ofPieChart" => SeriesKind::Pie,
        "doughnutChart" => SeriesKind::Doughnut,
        "scatterChart" => SeriesKind::Scatter,
        "bubbleChart" => SeriesKind::Bubble,
        "radarChart" => SeriesKind::Radar,
        "stockChart" => SeriesKind::Stock,
        "surfaceChart" | "surface3DChart" => SeriesKind::Surface,
        _ => return None,
    })
}

/// Calls `read` for each child of the element that `reader` has just entered, up to its end. `read`
/// must read or skip the whole child.
fn for_each_child<'a>(
    reader: &mut XmlReader<'a>,
    mut read: impl FnMut(&mut XmlReader<'a>, BytesStart<'a>) -> Result<(), Warning>,
) -> Result<(), Warning> {
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(element) => read(reader, element)?,
            XmlEvent::End => break,
            XmlEvent::Text(_) => {}
        }
    }
    Ok(())
}

/// The text directly in the element that `reader` has just entered.
fn read_content(reader: &mut XmlReader) -> Result<String, Warning> {
    let mut content = String::new();
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(_) => reader.skip_element()?,
            XmlEvent::End => break,
            XmlEvent::Text(text) => content += &text,
        }
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Category, Limits, SeriesKind, WarningCode};

    fn try_read(xml: &str, left: &mut usize) -> Result<(Chart, bool), Warning> {
        let mut reader = XmlReader::new("c.xml", xml, &Limits::default());
        reader.next_event().unwrap();
        Chart::read(&mut reader, left)
    }

    fn space(title: &str, plots: &str) -> String {
        format!(
            "<c:chartSpace><c:style/><c:chart>{title}<c:autoTitleDeleted val='0'/><c:plotArea>\
             <c:layout/>{plots}<c:catAx><c:title><c:tx><c:rich><a:p><a:r><a:t>axis</a:t></a:r></a:p>\
             </c:rich></c:tx></c:title></c:catAx></c:plotArea><c:legend/></c:chart>\
             <c:externalData/></c:chartSpace>"
        )
    }

    fn read(plots: &str) -> Chart {
        let (chart, is_complete) = try_read(&space("", plots), &mut 1000).unwrap();
        assert!(is_complete);
        chart
    }

    /// The points are written as `0=a 2=b`.
    fn points(list: &str) -> String {
        list.split_whitespace()
            .map(|point| {
                let (index, value) = point.split_once('=').unwrap();
                format!("<c:pt idx='{index}'><c:v>{value}</c:v></c:pt>")
            })
            .collect()
    }

    fn cache(kind: &str, format: &str, count: &str, list: &str) -> String {
        let format = match format {
            "" => String::new(),
            _ => format!("<c:formatCode>{format}</c:formatCode>"),
        };
        format!(
            "<c:{kind}Ref><c:f>Sheet1!$A$1</c:f><c:{kind}Cache>{format}<c:ptCount val='{count}'/>{}\
             </c:{kind}Cache></c:{kind}Ref>",
            points(list)
        )
    }

    fn series(content: &str) -> String {
        format!(
            "<c:ser><c:idx val='0'/><c:order val='0'/>{content}<c:extLst><c:ext><c:val/></c:ext>\
             </c:extLst></c:ser>"
        )
    }

    fn values(list: &str) -> String {
        format!("<c:val>{}</c:val>", cache("num", "General", "3", list))
    }

    fn categories(source: &str) -> String {
        format!("<c:cat>{source}</c:cat>")
    }

    fn text(text: &str) -> Option<Category> {
        Some(Category::Text(text.into()))
    }

    #[test]
    fn columns_and_a_line_with_shared_categories() {
        let months = categories(&cache("str", "", "3", "0=4月 1=5月 2=6月"));
        let name = |name| format!("<c:tx>{}</c:tx>", cache("str", "", "1", name));
        let percent = cache("num", "0.0%", "3", "0=0.98 1=1.04 2=1.1");
        let chart = read(
            &("<c:barChart><c:barDir val='col'/>".to_owned()
                + &series(&(name("0=売上") + &months + &values("0=1200 1=8.1999999999999993")))
                + "</c:barChart><c:lineChart>"
                + &series(
                    &(name("0=前年比 1=(%)") + &months + &format!("<c:val>{percent}</c:val>")),
                )
                + "</c:lineChart>"),
        );
        assert_eq!(chart.title, None);
        assert_eq!(chart.categories, [text("4月"), text("5月"), text("6月")]);
        assert_eq!(chart.category_format, None);
        let [sales, ratio] = &*chart.series else {
            panic!("{chart:?}");
        };
        assert_eq!(
            (sales.kind, sales.name.as_deref()),
            (SeriesKind::Column, Some("売上"))
        );
        assert_eq!(sales.values, [Some(1200.0), Some(8.2), None]);
        assert_eq!(sales.format, None);
        assert_eq!(
            (ratio.kind, ratio.name.as_deref()),
            (SeriesKind::Line, Some("前年比 (%)"))
        );
        assert_eq!(ratio.values, [Some(0.98), Some(1.04), Some(1.1)]);
        assert_eq!(ratio.format.as_deref(), Some("0.0%"));
        assert!(sales.categories.is_empty() && ratio.categories.is_empty());
    }

    #[test]
    fn kinds() {
        for (plot, kind) in [
            ("barChart", SeriesKind::Column),
            ("bar3DChart", SeriesKind::Column),
            ("lineChart", SeriesKind::Line),
            ("line3DChart", SeriesKind::Line),
            ("areaChart", SeriesKind::Area),
            ("area3DChart", SeriesKind::Area),
            ("pieChart", SeriesKind::Pie),
            ("pie3DChart", SeriesKind::Pie),
            ("ofPieChart", SeriesKind::Pie),
            ("doughnutChart", SeriesKind::Doughnut),
            ("scatterChart", SeriesKind::Scatter),
            ("bubbleChart", SeriesKind::Bubble),
            ("radarChart", SeriesKind::Radar),
            ("stockChart", SeriesKind::Stock),
            ("surfaceChart", SeriesKind::Surface),
            ("surface3DChart", SeriesKind::Surface),
        ] {
            let chart = read(&format!("<c:{plot}><c:ser/></c:{plot}>"));
            assert_eq!(chart.series.len(), 1, "{plot}");
            assert_eq!(chart.series[0].kind, kind, "{plot}");
        }
        // The direction counts for the whole plot, wherever it is.
        let chart = read("<c:bar3DChart><c:ser/><c:barDir val='bar'/><c:ser/></c:bar3DChart>");
        assert_eq!(chart.series.len(), 2);
        assert!(
            chart
                .series
                .iter()
                .all(|series| series.kind == SeriesKind::Bar)
        );
        let chart = read(
            "<c:lineChart><c:ser/></c:lineChart><c:barChart><c:barDir val='bar'/><c:ser/></c:barChart>",
        );
        let kinds: Vec<_> = chart.series.iter().map(|series| series.kind).collect();
        assert_eq!(kinds, [SeriesKind::Line, SeriesKind::Bar]);
        assert_eq!(read("<c:newChart><c:ser/></c:newChart>").series, []);
    }

    #[test]
    fn titles() {
        let rich = |text: &str| {
            format!("<c:title><c:tx><c:rich><a:bodyPr/>{text}</c:rich></c:tx><c:layout/></c:title>")
        };
        let linked = format!(
            "<c:title><c:tx>{}</c:tx></c:title>",
            cache("str", "", "1", "0=売上")
        );
        for (title, expected) in [
            (
                rich(
                    "<a:p><a:r><a:t>売上</a:t></a:r></a:p><a:p><a:r><a:t>と利益</a:t></a:r></a:p>",
                ),
                Some("売上\nと利益"),
            ),
            (rich("<a:p><a:r><a:t> </a:t></a:r></a:p>"), None),
            (linked, Some("売上")),
            ("<c:title><c:overlay/></c:title>".into(), None),
            (String::new(), None),
        ] {
            let (chart, _) = try_read(&space(&title, ""), &mut 9).unwrap();
            assert_eq!(chart.title.as_deref(), expected, "{title}");
        }
    }

    #[test]
    fn missing_and_unusable_points() {
        for (count, list, expected) in [
            ("3", "2=3 0=1", vec![Some(1.0), None, Some(3.0)]),
            ("2", "", vec![None, None]),
            ("1", "0=1 2=3", vec![Some(1.0), None, Some(3.0)]),
            ("x", "0=1", vec![Some(1.0)]),
            (
                "4",
                "0=#N/A 1=NaN 2=1e999 3=-1e-3",
                vec![None, None, None, Some(-0.001)],
            ),
            ("1", "-1=5 0=1", vec![Some(1.0)]),
        ] {
            let source = cache("num", "", count, list);
            let chart = read(&format!(
                "<c:pieChart>{}</c:pieChart>",
                series(&format!("<c:val>{source}</c:val>"))
            ));
            assert_eq!(chart.series[0].values, expected, "{count} {list}");
        }
    }

    #[test]
    fn dates_and_literals() {
        let dates = categories(&cache("num", "yyyy/m/d", "2", "0=37261.0 1=37262.5"));
        let literal = "<c:tx><c:v>直接</c:v></c:tx><c:val><c:numLit><c:formatCode>0</c:formatCode>\
                       <c:ptCount val='1'/><c:pt idx='0'><c:v> 7 </c:v></c:pt></c:numLit></c:val>";
        let chart = read(&format!(
            "<c:lineChart>{}</c:lineChart>",
            series(&(literal.to_owned() + &dates))
        ));
        let numbers = [37261.0, 37262.5].map(|number| Some(Category::Number(number)));
        assert_eq!(chart.categories, numbers);
        assert_eq!(chart.category_format.as_deref(), Some("yyyy/m/d"));
        let first = &chart.series[0];
        assert_eq!(first.name.as_deref(), Some("直接"));
        assert_eq!(
            (&*first.values, first.format.as_deref()),
            (&[Some(7.0)][..], Some("0"))
        );
        let literal = categories("<c:strLit><c:pt idx='1'><c:v>b</c:v></c:pt></c:strLit>");
        let chart = read(&format!("<c:lineChart>{}</c:lineChart>", series(&literal)));
        assert_eq!(chart.categories, [None, text("b")]);
    }

    #[test]
    fn a_series_keeps_only_categories_that_differ() {
        let own = |list| series(&categories(&cache("str", "", "2", list)));
        let dates = |format| series(&categories(&cache("num", format, "1", "0=1")));
        let chart = read(&format!(
            "<c:lineChart>{}{}{}{}</c:lineChart>",
            series(""),
            own("0=a 1=b"),
            own("0=a"),
            own("0=a 1=b")
        ));
        assert_eq!(chart.categories, [text("a"), text("b")]);
        let kept: Vec<_> = chart
            .series
            .iter()
            .map(|series| series.categories.len())
            .collect();
        assert_eq!(kept, [0, 0, 2, 0]);
        let chart = read(&format!(
            "<c:lineChart>{}{}</c:lineChart>",
            dates("m/d"),
            dates("0")
        ));
        assert_eq!(chart.series[0].category_format, None);
        assert_eq!(chart.series[1].categories, [Some(Category::Number(1.0))]);
        assert_eq!(chart.series[1].category_format.as_deref(), Some("0"));
    }

    fn nested(count: usize, levels: &[&str]) -> String {
        let levels: String = levels
            .iter()
            .map(|list| format!("<c:lvl>{}</c:lvl>", points(list)))
            .collect();
        let source = format!(
            "<c:multiLvlStrRef><c:f/><c:multiLvlStrCache><c:ptCount val='{count}'/>{levels}\
             </c:multiLvlStrCache></c:multiLvlStrRef>"
        );
        format!("<c:barChart>{}</c:barChart>", series(&categories(&source)))
    }

    #[test]
    fn nested_categories_go_from_the_outer_level_to_the_inner_one() {
        let levels = |levels: [&str; 2]| {
            let levels = levels.map(|text| (!text.is_empty()).then(|| text.to_owned()));
            Some(Category::Levels(levels.to_vec()))
        };
        // The file starts with the inner level, and an outer label holds until the next one.
        assert_eq!(
            read(&nested(4, &["0=3月 1=4月 3=6月", "1=2025年 3=2026年"])).categories,
            [
                levels(["", "3月"]),
                levels(["2025年", "4月"]),
                levels(["2025年", ""]),
                levels(["2026年", "6月"]),
            ]
        );
        assert_eq!(read(&nested(1, &["0=a"])).categories, [text("a")]);
    }

    #[test]
    fn scatter_and_bubble_charts_have_x_for_each_series() {
        let source = |name, kind, format, list| {
            format!("<c:{name}>{}</c:{name}>", cache(kind, format, "2", list))
        };
        let content = source("xVal", "num", "0.0", "0=0.7 1=1.8")
            + &source("yVal", "num", "0", "0=2.7 1=3.2")
            + &source("bubbleSize", "num", "0", "0=10");
        let names = source("xVal", "str", "", "0=a 1=b");
        let chart = read(&format!(
            "<c:bubbleChart>{}{}{}</c:bubbleChart>",
            series(&content),
            series(&content),
            series(&names)
        ));
        assert!(chart.categories.is_empty());
        for series in &chart.series[..2] {
            assert_eq!(series.x, [0.7, 1.8].map(|x| Some(Category::Number(x))));
            assert_eq!(series.x_format.as_deref(), Some("0.0"));
            assert_eq!(series.values, [Some(2.7), Some(3.2)]);
            assert_eq!(series.format.as_deref(), Some("0"));
            assert_eq!(series.sizes, [Some(10.0), None]);
        }
        assert_eq!(chart.series[2].x, [text("a"), text("b")]);
    }

    #[test]
    fn stops_at_the_limit() {
        let content = categories(&cache("str", "", "3", "0=a 1=b 2=c")) + &values("0=1 1=2 2=3");
        let plots = format!(
            "<c:pieChart>{}{}</c:pieChart>",
            series(&content),
            series(&content)
        );
        // The second series repeats the categories, which then count once.
        for (limit, left, is_complete, lengths) in [
            (12, 1, true, vec![3, 3]),
            (11, 0, true, vec![3, 3]),
            (7, 0, false, vec![3]),
            (6, 0, false, vec![2]),
            (3, 0, false, vec![0]),
            (0, 0, false, vec![]),
        ] {
            let mut remaining = limit;
            let (chart, complete) = try_read(&space("", &plots), &mut remaining).unwrap();
            let found: Vec<_> = chart
                .series
                .iter()
                .map(|series| series.values.len())
                .collect();
            assert_eq!(
                (remaining, complete, found),
                (left, is_complete, lengths),
                "{limit}"
            );
        }
        for huge in ["4000000000", "18446744073709551615"] {
            for list in [String::new(), format!("0=1 {huge}=2")] {
                let source = cache("num", "", huge, &list);
                let plots = series(&format!("<c:val>{source}</c:val>"));
                let plots = format!("<c:pieChart>{plots}</c:pieChart>");
                let (chart, is_complete) = try_read(&space("", &plots), &mut 5).unwrap();
                assert_eq!((chart.series[0].values.len(), is_complete), (4, false));
            }
        }
    }

    #[test]
    fn shared_categories_need_no_room_of_their_own() {
        let shared = categories(&cache("str", "", "4", "0=a 1=b 2=c 3=d"));
        let plots = format!(
            "<c:pieChart>{}{}</c:pieChart>",
            series(&(shared.clone() + &values("0=1"))),
            series(&(shared + &values("0=2")))
        );
        // Two series, four categories and twice three values.
        let mut left = 12;
        let (chart, is_complete) = try_read(&space("", &plots), &mut left).unwrap();
        assert_eq!((is_complete, left), (true, 0));
        assert!(chart.series[1].categories.is_empty());
        assert_eq!(chart.series[1].values, [Some(2.0), None, None]);
    }

    /// Building the categories again for each series would take minutes here.
    #[test]
    fn many_series_with_the_same_large_categories_are_fast() {
        let categories = "<c:cat><c:multiLvlStrCache><c:ptCount val='15000'/><c:lvl/>\
                          <c:lvl><c:pt idx='0'><c:v>a</c:v></c:pt></c:lvl></c:multiLvlStrCache></c:cat>";
        let plots = format!(
            "<c:lineChart>{}</c:lineChart>",
            series(categories).repeat(15_000)
        );
        let start = std::time::Instant::now();
        let (chart, is_complete) = try_read(&space("", &plots), &mut 100_000).unwrap();
        assert!(start.elapsed().as_secs() < 15);
        assert!(is_complete);
        assert_eq!(
            (chart.categories.len(), chart.series.len()),
            (15_000, 15_000)
        );
    }

    #[test]
    fn names_and_titles_need_no_room() {
        let name = format!("<c:tx>{}</c:tx>", cache("str", "", "2", "0=前年比 1=(%)"));
        let plots = format!("<c:pieChart>{}</c:pieChart>", series(&name));
        let title = format!("<c:title>{name}</c:title>");
        let (chart, is_complete) = try_read(&space(&title, &plots), &mut 1).unwrap();
        assert!(is_complete);
        assert_eq!(chart.title.as_deref(), Some("前年比 (%)"));
        assert_eq!(chart.series[0].name, chart.title);
    }

    /// Otherwise one long label could take the memory of a million.
    #[test]
    fn copies_of_a_long_outer_label_count_too() {
        let long = "x".repeat(3200);
        let xml = nested(1000, &["999=b", &format!("0={long}")]);
        let mut left = 3001;
        let (chart, is_complete) = try_read(&space("", &xml), &mut left).unwrap();
        assert!(!is_complete);
        let copies = chart
            .categories
            .iter()
            .filter(|category| {
                matches!(category, Some(Category::Levels(levels)) if levels[0].is_some())
            })
            .count();
        assert_eq!((copies, left), (10, 0));
    }

    #[test]
    fn malformed_xml_is_an_error() {
        let error = try_read("<c:chartSpace><c:chart>", &mut 9).unwrap_err();
        assert_eq!(error.code, WarningCode::XmlMalformed);
    }
}
