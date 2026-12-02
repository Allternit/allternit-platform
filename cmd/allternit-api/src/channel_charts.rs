//! Chart images for channel cards (OpenUI channels, step 8).
//!
//! `@openuidev/channels` hands back `ChartSpec`s next to the provider payload; its own PNG
//! renderer needs a native node module we don't ship, so the PNG is drawn here from the spec
//! with the resvg/usvg/tiny-skia already in this crate. The payload keeps a placeholder
//! image reference where the chart goes: [`take_placeholder_images`] (Slack) drops it and
//! [`point_media_at_attachments`] (Discord) rewrites it to `attachment://<file>`.

use serde_json::Value;

use crate::answer_contract::ChannelChartSpec;
use crate::channel_files::ChannelFile;

pub const WIDTH: u32 = 800;
pub const HEIGHT: u32 = 450;
/// Most charts one card sends (a platform message holds a handful of files).
pub const MAX_CHARTS: usize = 4;

const PALETTE: [&str; 6] = [
    "#2f6fed", "#e8590c", "#2b9348", "#9c36b5", "#d6336c", "#0c8599",
];

fn esc(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c if c.is_control() => " ".to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!(
            "{}…",
            s.chars().take(n.saturating_sub(1)).collect::<String>()
        )
    }
}

fn fmt_num(v: f64) -> String {
    if v.abs() >= 1000.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

/// The chart as SVG (800x450, white background).
pub fn chart_svg(spec: &ChannelChartSpec) -> String {
    let (w, h) = (WIDTH as f64, HEIGHT as f64);
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{HEIGHT}\" viewBox=\"0 0 {WIDTH} {HEIGHT}\" font-family=\"sans-serif\"><rect width=\"{WIDTH}\" height=\"{HEIGHT}\" fill=\"#ffffff\"/>"
    );
    if let Some(t) = spec.title.as_deref().filter(|t| !t.is_empty()) {
        s += &format!("<text x=\"{}\" y=\"34\" font-size=\"22\" font-weight=\"bold\" fill=\"#1f2328\">{}</text>", 24, esc(&short(t, 70)));
    }
    let n = spec.values.len();
    let vals: Vec<f64> = spec
        .values
        .iter()
        .map(|v| if v.is_finite() { *v } else { 0.0 })
        .collect();
    let label = |i: usize| spec.labels.get(i).cloned().unwrap_or_default();
    let kind = spec.kind.to_ascii_lowercase();
    if n == 0 {
        return s + "</svg>";
    }
    if kind.contains("pie") || kind.contains("donut") {
        let total: f64 = vals
            .iter()
            .map(|v| v.max(0.0))
            .sum::<f64>()
            .max(f64::MIN_POSITIVE);
        let (cx, cy, r) = (230.0, 250.0, 150.0);
        let mut a0 = -std::f64::consts::FRAC_PI_2;
        for (i, v) in vals.iter().enumerate() {
            let frac = v.max(0.0) / total;
            let a1 = a0 + frac * std::f64::consts::TAU;
            let (x0, y0, x1, y1) = (
                cx + r * a0.cos(),
                cy + r * a0.sin(),
                cx + r * a1.cos(),
                cy + r * a1.sin(),
            );
            let large = i32::from(frac > 0.5);
            let color = PALETTE[i % PALETTE.len()];
            if frac >= 0.9999 {
                s += &format!("<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" fill=\"{color}\"/>");
            } else if frac > 0.0 {
                s += &format!("<path d=\"M{cx},{cy} L{x0:.1},{y0:.1} A{r},{r} 0 {large} 1 {x1:.1},{y1:.1} Z\" fill=\"{color}\"/>");
            }
            let ly = 110.0 + i as f64 * 28.0;
            s += &format!(
                "<rect x=\"460\" y=\"{}\" width=\"16\" height=\"16\" fill=\"{color}\"/><text x=\"486\" y=\"{}\" font-size=\"16\" fill=\"#1f2328\">{} ({})</text>",
                ly - 13.0,
                ly,
                esc(&short(&label(i), 28)),
                fmt_num(*v)
            );
            a0 = a1;
        }
        return s + "</svg>";
    }
    // Axes for bar / line / area.
    let (left, right, top, bottom) = (70.0, w - 30.0, 60.0, h - 70.0);
    let max = vals.iter().cloned().fold(0.0_f64, f64::max);
    let min = vals.iter().cloned().fold(0.0_f64, f64::min);
    let span = if (max - min).abs() < f64::EPSILON {
        1.0
    } else {
        max - min
    };
    let y_of = |v: f64| bottom - (v - min) / span * (bottom - top);
    for k in 0..=4 {
        let v = min + span * k as f64 / 4.0;
        let y = y_of(v);
        s += &format!(
            "<line x1=\"{left}\" y1=\"{y:.1}\" x2=\"{right}\" y2=\"{y:.1}\" stroke=\"#e5e7eb\"/><text x=\"{}\" y=\"{:.1}\" font-size=\"13\" text-anchor=\"end\" fill=\"#57606a\">{}</text>",
            left - 8.0,
            y + 4.0,
            fmt_num(v)
        );
    }
    let slot = (right - left) / n as f64;
    let color = PALETTE[0];
    if kind.contains("line") || kind.contains("area") {
        let pts: Vec<(f64, f64)> = vals
            .iter()
            .enumerate()
            .map(|(i, v)| (left + slot * (i as f64 + 0.5), y_of(*v)))
            .collect();
        if kind.contains("area") {
            let mut d = format!("M{:.1},{bottom}", pts[0].0);
            for (x, y) in &pts {
                d += &format!(" L{x:.1},{y:.1}");
            }
            d += &format!(" L{:.1},{bottom} Z", pts[pts.len() - 1].0);
            s += &format!("<path d=\"{d}\" fill=\"{color}\" fill-opacity=\"0.18\"/>");
        }
        let line: Vec<String> = pts.iter().map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
        s += &format!(
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"3\"/>",
            line.join(" ")
        );
        for (x, y) in &pts {
            s += &format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4\" fill=\"{color}\"/>");
        }
    } else {
        let zero = y_of(0.0);
        for (i, v) in vals.iter().enumerate() {
            let bw = (slot * 0.6).min(90.0);
            let x = left + slot * (i as f64 + 0.5) - bw / 2.0;
            let y = y_of(*v);
            let (y0, hh) = if y < zero {
                (y, zero - y)
            } else {
                (zero, y - zero)
            };
            s += &format!("<rect x=\"{x:.1}\" y=\"{y0:.1}\" width=\"{bw:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"{color}\"/>", hh.max(1.0));
        }
    }
    for i in 0..n {
        let x = left + slot * (i as f64 + 0.5);
        let max_chars = ((slot / 8.0) as usize).clamp(4, 14);
        s += &format!("<text x=\"{x:.1}\" y=\"{}\" font-size=\"13\" text-anchor=\"middle\" fill=\"#57606a\">{}</text>", bottom + 22.0, esc(&short(&label(i), max_chars)));
    }
    if let Some(x) = spec.x_label.as_deref().filter(|t| !t.is_empty()) {
        s += &format!("<text x=\"{}\" y=\"{}\" font-size=\"14\" text-anchor=\"middle\" fill=\"#57606a\">{}</text>", (left + right) / 2.0, h - 14.0, esc(&short(x, 60)));
    }
    if let Some(y) = spec.y_label.as_deref().filter(|t| !t.is_empty()) {
        s += &format!("<text x=\"18\" y=\"{}\" font-size=\"14\" text-anchor=\"middle\" fill=\"#57606a\" transform=\"rotate(-90 18 {})\">{}</text>", (top + bottom) / 2.0, (top + bottom) / 2.0, esc(&short(y, 40)));
    }
    s + "</svg>"
}

/// Draw `spec` as an 800x450 PNG.
pub fn render_png(spec: &ChannelChartSpec) -> Result<Vec<u8>, String> {
    let svg = chart_svg(spec);
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &fonts)
        .map_err(|e| format!("chart svg: {e}"))?;
    let mut pixmap = tiny_skia::Pixmap::new(WIDTH, HEIGHT).ok_or("chart pixmap")?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|e| format!("chart png: {e}"))
}

/// The file name a chart is attached under.
pub fn file_name(spec: &ChannelChartSpec) -> String {
    let id: String = spec
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    format!("chart-{}.png", if id.is_empty() { "1" } else { &id })
}

/// PNG attachments for the card's charts (at most [`MAX_CHARTS`]). A chart that fails to
/// draw is skipped: the card still goes out and its table/text carry the numbers.
pub fn chart_files(charts: &[ChannelChartSpec]) -> Vec<(String, ChannelFile)> {
    charts
        .iter()
        .take(MAX_CHARTS)
        .filter_map(|c| match render_png(c) {
            Ok(data) => {
                let name = file_name(c);
                Some((
                    c.id.clone(),
                    ChannelFile {
                        filename: name,
                        mime: "image/png".into(),
                        data,
                    },
                ))
            }
            Err(e) => {
                tracing::warn!(chart = %c.id, "chart png failed: {e}");
                None
            }
        })
        .collect()
}

/// The placeholder `@openuidev/channels@0.3.0` puts where a Slack chart image goes
/// (`CHART_PLACEHOLDER_URL`, `src/slack/charts.ts`).
const SLACK_PLACEHOLDER_URL: &str = "https://placehold.co/1x1.png";
/// The Teams chart marker prefix (`https://openui-chart.invalid/<chartId>`); the same
/// compiler family, accepted so a shared card shape never leaves a dead image.
const MARKER_PREFIX: &str = "https://openui-chart.invalid/";

/// A URL the compiler put where a chart image goes: exactly the Slack placeholder URL or the
/// chart marker host. Real image URLs that merely mention "chart" are left alone.
fn is_placeholder(url: &str) -> bool {
    let u = url.trim();
    u.eq_ignore_ascii_case(SLACK_PLACEHOLDER_URL)
        || u.to_ascii_lowercase().starts_with(MARKER_PREFIX)
}

/// Discord's compiler already writes `attachment://<chartId>.png`; we upload the file as
/// `chart-<chartId>.png`. The attachment name to use when `url` is one of those references.
fn attachment_for(url: &str, names: &[String]) -> Option<String> {
    let id = url.strip_prefix("attachment://")?.strip_suffix(".png")?;
    let want = format!("chart-{id}.png");
    names.iter().find(|n| **n == want).cloned()
}

/// Slack: drop top-level `image` blocks (and the accessory images) that point at the chart
/// placeholder. The PNG is uploaded into the message's thread instead, so no card ever shows
/// a dead image. Returns how many placeholders were removed.
pub fn take_placeholder_images(blocks: &mut Value) -> usize {
    let Some(list) = blocks.as_array_mut() else {
        return 0;
    };
    let before = list.len();
    list.retain(|b| !(b["type"] == "image" && b["image_url"].as_str().is_some_and(is_placeholder)));
    let mut removed = before - list.len();
    for b in list.iter_mut() {
        if b["accessory"]["type"] == "image"
            && b["accessory"]["image_url"]
                .as_str()
                .is_some_and(is_placeholder)
        {
            if let Some(o) = b.as_object_mut() {
                o.remove("accessory");
                removed += 1;
            }
        }
    }
    removed
}

/// Discord (Components V2): rewrite every media url that is a chart placeholder to the
/// attachment of the same position (`attachment://chart-<id>.png`). Returns how many were
/// rewritten; placeholders beyond the available names are removed with their item.
pub fn point_media_at_attachments(components: &mut Value, names: &[String]) -> usize {
    fn walk(v: &mut Value, names: &[String], next: &mut usize) -> usize {
        let mut done = 0;
        match v {
            Value::Object(m) => {
                if let Some(url) = m.get("url").and_then(Value::as_str).map(str::to_string) {
                    if let Some(name) = attachment_for(&url, names) {
                        m.insert("url".into(), Value::String(format!("attachment://{name}")));
                        done += 1;
                    } else if is_placeholder(&url) {
                        if let Some(name) = names.get(*next) {
                            m.insert("url".into(), Value::String(format!("attachment://{name}")));
                            *next += 1;
                            done += 1;
                        }
                    }
                }
                for (_, c) in m.iter_mut() {
                    done += walk(c, names, next);
                }
            }
            Value::Array(a) => {
                for c in a.iter_mut() {
                    done += walk(c, names, next);
                }
            }
            _ => {}
        }
        done
    }
    let mut next = 0;
    walk(components, names, &mut next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(kind: &str) -> ChannelChartSpec {
        ChannelChartSpec {
            id: "c1".into(),
            kind: kind.into(),
            labels: vec!["Mon".into(), "Tue".into(), "Wed".into()],
            values: vec![3.0, 5.0, 2.0],
            title: Some("Visits".into()),
            series: None,
            x_label: Some("Day".into()),
            y_label: Some("Count".into()),
        }
    }

    #[test]
    fn every_chart_kind_draws_a_png_of_the_right_size() {
        for kind in ["bar", "line", "area", "pie"] {
            let png = render_png(&spec(kind)).expect(kind);
            assert!(png.len() > 200, "{kind}: png too small");
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
            let img = image::load_from_memory(&png).unwrap();
            assert_eq!((img.width(), img.height()), (WIDTH, HEIGHT), "{kind}");
        }
    }

    #[test]
    fn empty_and_hostile_specs_still_draw() {
        let mut s = spec("bar");
        s.values.clear();
        assert!(render_png(&s).is_ok());
        let mut s = spec("bar");
        s.title = Some("</svg><script>\"&".into());
        s.values = vec![f64::NAN, f64::INFINITY, -4.0];
        assert!(render_png(&s).is_ok());
    }

    #[test]
    fn slack_placeholder_image_blocks_are_dropped() {
        let mut blocks = json!([
            { "type": "section", "text": { "type": "mrkdwn", "text": "x" } },
            { "type": "image", "image_url": "https://placehold.co/1x1.png", "alt_text": "c" },
            { "type": "image", "image_url": "https://files.example/real.png", "alt_text": "r" }
        ]);
        assert_eq!(take_placeholder_images(&mut blocks), 1);
        let urls = blocks.to_string();
        assert!(!urls.contains("placehold.co"), "placeholder url gone");
        assert!(urls.contains("real.png"));
        assert_eq!(blocks.as_array().unwrap().len(), 2);
    }

    #[test]
    fn discord_placeholder_media_points_at_the_attachment() {
        let mut comps = json!([{ "type": 17, "components": [
            { "type": 12, "items": [{ "media": { "url": "https://placehold.co/1x1.png" } }] }
        ]}]);
        let files = chart_files(&[spec("bar")]);
        let names: Vec<String> = files.iter().map(|(_, f)| f.filename.clone()).collect();
        assert_eq!(names, vec!["chart-c1.png".to_string()]);
        assert_eq!(point_media_at_attachments(&mut comps, &names), 1);
        assert!(comps.to_string().contains("attachment://chart-c1.png"));
        assert!(!comps.to_string().contains("placehold.co"));
    }

    #[test]
    fn the_compilers_own_attachment_name_maps_to_the_uploaded_file() {
        let names = vec!["chart-c1.png".to_string()];
        let mut comps =
            json!([{ "type": 12, "items": [{ "media": { "url": "attachment://c1.png" } }] }]);
        assert_eq!(point_media_at_attachments(&mut comps, &names), 1);
        assert!(comps.to_string().contains("attachment://chart-c1.png"));
    }

    #[test]
    fn only_the_real_placeholders_match() {
        assert!(is_placeholder("https://placehold.co/1x1.png"));
        assert!(is_placeholder("https://openui-chart.invalid/c1"));
        assert!(!is_placeholder(
            "https://cdn.example.com/chart-of-the-week.png"
        ));
        assert!(!is_placeholder("https://example.com/placeholder.png"));
    }
}
