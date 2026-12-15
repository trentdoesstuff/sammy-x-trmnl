use std::sync::OnceLock;

use fontdue::Font;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::{ExtendedColorType, GrayImage, ImageEncoder, Luma};

pub struct HeatRow<'a> {
    pub label: &'a str,
    pub gains: &'a [Option<i64>],
    /// This row is the calendar day the image was built for.
    pub today: bool,
}

pub struct ScreenContent<'a> {
    pub account_name: &'a str,
    pub username: &'a str,
    pub followers: u64,
    pub following: u64,
    pub posts: u64,
    pub lists: Option<u64>,
    pub post_text: &'a str,
    pub post_time: &'a str,
    pub likes: u64,
    pub reposts: u64,
    pub replies: u64,
    pub quotes: Option<u64>,
    pub bookmarks: Option<u64>,
    pub views: Option<u64>,
    /// When this image's data was saved, such as "updated: 12/08 13:00".
    pub updated: &'a str,
    /// Clock hours shown as columns of the best-hour heatmap, oldest hour first.
    pub heat_hours: &'a [u32],
    pub heat_rows: &'a [HeatRow<'a>],
    /// Hour of day and follower gain for the strongest cell.
    pub best_hour: Option<(u32, i64)>,
    /// Hour-over-hour follower deltas, at most the last eight, oldest first.
    pub hourly: &'a [i64],
    /// Military hour of each hourly bar, such as "09".
    pub hourly_labels: &'a [&'a str],
    /// Close-to-close follower deltas for recent days, oldest first.
    pub daily: &'a [i64],
    pub daily_labels: &'a [&'a str],
}

pub fn render_png(content: &ScreenContent<'_>, width: u32, height: u32) -> Vec<u8> {
    let mut img = GrayImage::from_pixel(width, height, Luma([255]));
    // The panel crops a few pixels at the left and bottom, so keep the ink inside a white margin.
    let margin = (width * 24 / 800).clamp(16, 64);
    let inner_w = width.saturating_sub(margin * 2);
    let inner_h = height.saturating_sub(margin * 2);
    let mid = inner_w / 2;
    fill_rect(
        &mut img,
        (margin + mid) as i32,
        margin as i32,
        4,
        inner_h as i32,
        0,
    );

    let scale = (width / 400).clamp(2, 5);
    draw_half(
        &mut img,
        margin,
        margin,
        mid,
        inner_h,
        scale,
        "Post",
        content.post_time,
        content.post_text,
        content,
    );
    draw_account(
        &mut img,
        margin + mid + 4,
        margin,
        inner_w - mid - 4,
        inner_h,
        scale,
        content,
    );

    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, PngFilter::Sub)
        .write_image(img.as_raw(), width, height, ExtendedColorType::L8)
        .expect("encode screen png");
    bytes
}

fn signed(value: i64) -> String {
    if value > 0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

fn short_hour(hour: u32) -> String {
    let hour = hour % 24;
    let (clock, suffix) = match hour {
        0 => (12, "am"),
        1..=11 => (hour, "am"),
        12 => (12, "pm"),
        _ => (hour - 12, "pm"),
    };
    format!("{clock}{suffix}")
}

fn best_hour_title(hour: u32, gain: i64) -> String {
    let people = if gain.abs() == 1 {
        "follower"
    } else {
        "followers"
    };
    format!(
        "Best hour: {} {} {people}",
        short_hour(hour),
        signed(gain)
    )
}

fn bold() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| load_font(include_bytes!("../fonts/AtkinsonHyperlegible-Bold.ttf")))
}

fn load_font(bytes: &[u8]) -> Font {
    Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("atkinson hyperlegible")
}

/// Body size. At the 800px panel this is 16px.
fn body_px(scale: u32) -> u32 {
    8 * scale.max(1)
}

/// Stats, hours, and other secondary text. At the 800px panel this is 13px.
fn small_px(scale: u32) -> u32 {
    body_px(scale).saturating_sub(3).max(11)
}

fn line_box(px: u32) -> u32 {
    let size = px.max(1) as f32;
    let height = |font: &Font| {
        font.horizontal_line_metrics(size)
            .map(|metrics| metrics.new_line_size.ceil() as u32)
            .unwrap_or(px.max(1))
    };
    height(bold()).max(px.max(1))
}

fn text_width(font: &Font, text: &str, px: u32) -> u32 {
    let size = px.max(1) as f32;
    let mut width = 0.0f32;
    let mut previous = None;
    for ch in text.chars() {
        if let Some(previous) = previous {
            width += font.horizontal_kern(previous, ch, size).unwrap_or(0.0);
        }
        width += font.metrics(ch, size).advance_width;
        previous = Some(ch);
    }
    width.ceil() as u32
}

fn draw_account(
    img: &mut GrayImage,
    x: u32,
    y0: u32,
    width: u32,
    height: u32,
    scale: u32,
    content: &ScreenContent<'_>,
) {
    let px = body_px(scale);
    let step = line_box(px);
    let pad = scale * 2;
    let bar_h = step + pad;
    let bottom = y0 + height;
    let limit = x + width;
    fill_rect(img, x as i32, y0 as i32, width as i32, bar_h as i32, 0);
    draw_bold(
        img,
        "Account",
        x + pad,
        y0 + (bar_h.saturating_sub(step)) / 2,
        px,
        255,
        limit,
    );

    let mut y = y0 + bar_h + pad;
    let subtitle = format!("@{}", content.username);
    if y + step < bottom {
        draw_text(img, &subtitle, x + pad, y, px, 0, limit);
        y += step + pad;
    }

    let chart_slots = if content.daily.is_empty() { 1 } else { 2 };
    let chart_h = (height / 4).clamp(64, 120);
    let charts_top = bottom.saturating_sub(chart_h * chart_slots);
    let max_width = width.saturating_sub(pad * 2).max(1);
    let stats_h = step * 4;
    let name_bottom = charts_top.saturating_sub(stats_h + pad);
    for line in wrap(content.account_name, max_width, px) {
        if y + step > name_bottom {
            break;
        }
        draw_text(img, &line, x + pad, y, px, 0, limit);
        y += step;
    }
    let stats_y = (y + pad / 2).min(charts_top.saturating_sub(stats_h));
    draw_account_counts(img, x + pad, stats_y, max_width, px, content);

    draw_chart(
        img,
        x + pad,
        charts_top,
        width.saturating_sub(pad * 2),
        chart_h,
        scale,
        "",
        content.hourly,
        content.hourly_labels,
        "After the next hour",
    );
    if !content.daily.is_empty() {
        draw_chart(
            img,
            x + pad,
            charts_top + chart_h,
            width.saturating_sub(pad * 2),
            chart_h,
            scale,
            "7-day",
            content.daily,
            content.daily_labels,
            "",
        );
    }
}

fn draw_account_counts(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    px: u32,
    content: &ScreenContent<'_>,
) {
    let rows = [
        ("Followers", Some(content.followers)),
        ("Following", Some(content.following)),
        ("Posts", Some(content.posts)),
        ("Lists", content.lists),
    ];
    let values: Vec<String> = rows
        .iter()
        .map(|(_, value)| {
            value
                .map(compact)
                .unwrap_or_else(|| "n/a".to_string())
        })
        .collect();
    let font = bold();
    let label_width = rows
        .iter()
        .map(|(label, _)| text_width(font, label, px))
        .max()
        .unwrap_or(0);
    let number_width = values
        .iter()
        .map(|value| text_width(font, value, px))
        .max()
        .unwrap_or(0);
    let gap = (px / 2).max(8);
    let right = x + width;
    let mut number_x = x + label_width + gap;
    if number_x + number_width > right {
        number_x = right.saturating_sub(number_width);
    }
    let step = line_box(px);
    for (index, ((label, _), value)) in rows.iter().zip(values.iter()).enumerate() {
        let row_y = y + index as u32 * step;
        draw_text(img, label, x, row_y, px, 0, number_x.saturating_sub(4));
        let value_width = text_width(font, value, px);
        draw_text(
            img,
            value,
            number_x + number_width.saturating_sub(value_width),
            row_y,
            px,
            0,
            right,
        );
    }
}

fn draw_chart(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    scale: u32,
    title: &str,
    values: &[i64],
    labels: &[&str],
    empty: &str,
) {
    let px = body_px(scale);
    let step = line_box(px);
    let limit = x + width;
    if y + step > img.height() {
        return;
    }
    let header = if title.is_empty() {
        0
    } else {
        draw_text(img, title, x, y, px, 0, limit);
        step
    };
    let plot_y = y + header + scale;
    let plot_h = height.saturating_sub(header + scale + 6);
    if values.is_empty() {
        draw_text(img, empty, x, plot_y, px, 0, limit);
        return;
    }
    let (plot_x, plot_w) = plot_column(x, width, axis_gutter(values, small_px(scale)));
    let slot = (plot_w / values.len().max(1) as u32).max(1);
    let mut label_px = if labels.iter().any(|label| label.contains(':'))
        || labels.iter().all(|label| label.chars().count() <= 2)
    {
        small_px(scale)
    } else {
        px
    };
    if labels.iter().any(|label| label.contains(':')) {
        while label_px > 8
            && labels
                .iter()
                .any(|label| text_width(bold(), label, label_px) + 2 > slot)
        {
            label_px -= 1;
        }
    }
    let label_h = if labels.is_empty() {
        0
    } else {
        line_box(label_px)
    };
    // Keep the hour off the baseline. The bars and the labels share one column.
    let gap = if labels.is_empty() { 0 } else { 4 };
    let bar_h = plot_h.saturating_sub(label_h + gap);
    draw_bars(img, x, plot_y, width, bar_h, scale, values);
    if label_h > 0 {
        draw_bar_labels(
            img,
            plot_x,
            plot_y + bar_h + gap,
            plot_w,
            values.len(),
            labels,
            label_px,
        );
    }
}

/// Left edge and width of the bar columns. A gutter is kept only for a negative-axis label.
fn plot_column(x: u32, width: u32, gutter: u32) -> (u32, u32) {
    let gutter = gutter.min(width / 3);
    (x + gutter, width.saturating_sub(gutter))
}

fn axis_gutter(values: &[i64], px: u32) -> u32 {
    let min = values.iter().copied().min().unwrap_or(0);
    if min < 0 {
        text_width(bold(), &signed(min), px) + 6
    } else {
        0
    }
}

fn draw_bars(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    scale: u32,
    values: &[i64],
) {
    if values.is_empty() || width < 8 || height < 8 {
        return;
    }
    let px = small_px(scale);
    let label_h = line_box(px);
    let (plot_x, plot_w) = plot_column(x, width, axis_gutter(values, px));
    let max = values.iter().copied().max().unwrap_or(0);
    let min = values.iter().copied().min().unwrap_or(0);
    let peak = max.abs().max(min.abs()).max(1);
    let has_neg = min < 0;
    let top_label = signed(max);
    let bars_y = y + label_h;
    let bars_h = height.saturating_sub(label_h);
    if bars_h < 4 || plot_w < 4 {
        return;
    }
    let baseline = if has_neg {
        bars_y + bars_h / 2
    } else {
        bars_y + bars_h - 1
    };
    fill_rect(img, plot_x as i32, baseline as i32, plot_w as i32, 1, 0);
    if min < 0 {
        let low = signed(min);
        let low_y = (baseline + 1).min(y + height.saturating_sub(label_h));
        draw_text(img, &low, x, low_y, px, 0, plot_x);
    }
    let slot = (plot_w / values.len() as u32).max(1);
    let bar_w = (slot * 2 / 3).clamp(2, 16);
    let room = if has_neg {
        bars_h / 2
    } else {
        bars_h.saturating_sub(2)
    };
    let labels_fit = values
        .iter()
        .all(|value| text_width(bold(), &signed(*value), px) <= slot);
    if !labels_fit {
        draw_text(img, &top_label, x, y, px, 0, plot_x);
    }
    for (index, value) in values.iter().enumerate() {
        let text = signed(*value);
        let text_w = text_width(bold(), &text, px);
        let slot_x = plot_x + index as u32 * slot;
        if labels_fit {
            let text_x = slot_x + slot.saturating_sub(text_w) / 2;
            draw_text(img, &text, text_x, y, px, 0, slot_x + slot);
        }
        let bx = slot_x + slot.saturating_sub(bar_w) / 2;
        if *value == 0 {
            continue;
        }
        let mag = (value.unsigned_abs() as u32 * room / peak as u32).max(2);
        if *value > 0 {
            let top = baseline.saturating_sub(mag);
            fill_rect(img, bx as i32, top as i32, bar_w as i32, mag as i32, 0);
        } else {
            fill_rect(img, bx as i32, baseline as i32, bar_w as i32, mag as i32, 0);
        }
    }
}

fn draw_bar_labels(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    count: usize,
    labels: &[&str],
    px: u32,
) {
    if count == 0 {
        return;
    }
    let slot = (width / count as u32).max(1);
    for (index, label) in labels.iter().enumerate().take(count) {
        let text_w = text_width(bold(), label, px);
        let slot_x = x + index as u32 * slot;
        let text_x = slot_x + slot.saturating_sub(text_w) / 2;
        draw_text(img, label, text_x, y, px, 0, slot_x + slot);
    }
}

fn draw_half(
    img: &mut GrayImage,
    x: u32,
    y0: u32,
    width: u32,
    height: u32,
    scale: u32,
    title: &str,
    subtitle: &str,
    body: &str,
    content: &ScreenContent<'_>,
) {
    let px = body_px(scale);
    let small = small_px(scale);
    let step = line_box(px);
    let pad = scale * 2;
    let bar_h = step + pad;
    let bottom = y0 + height;
    fill_rect(img, x as i32, y0 as i32, width as i32, bar_h as i32, 0);
    let limit = x + width;
    draw_bold(
        img,
        title,
        x + pad,
        y0 + bar_h.saturating_sub(step) / 2,
        px,
        255,
        limit,
    );
    if !content.updated.is_empty() {
        let text_w = text_width(bold(), content.updated, small);
        let text_x = limit.saturating_sub(pad + text_w);
        let title_w = text_width(bold(), title, px);
        if text_x >= x + pad + title_w + pad {
            let text_y = y0 + bar_h.saturating_sub(line_box(small)) / 2;
            draw_text(img, content.updated, text_x, text_y, small, 255, limit);
        }
    }

    let mut y = y0 + bar_h + pad;
    if !subtitle.is_empty() && y + step < bottom {
        draw_text(img, subtitle, x + pad, y, px, 0, limit);
        y += step + pad;
    }

    let max_width = width.saturating_sub(pad * 2).max(1);
    let stat_px = small;
    let stats_h = stats_block_height(stat_px) + scale * 3;
    let heat_h = heatmap_height(content, width.saturating_sub(pad * 2), scale);
    let text_bottom = bottom.saturating_sub(stats_h + heat_h + pad);
    let plain = limit_post(body);
    for line in wrap(&plain, max_width, px) {
        if y + step > text_bottom {
            break;
        }
        draw_text(img, &line, x + pad, y, px, 0, limit);
        y += step;
    }
    y += scale;
    draw_stats(img, x + pad, y, width.saturating_sub(pad * 2), stat_px, content);
    y += stats_h;
    if heat_h > 0 && y + 8 * scale < bottom {
        draw_heatmap(
            img,
            x + pad,
            y,
            width.saturating_sub(pad * 2),
            scale,
            content,
        );
    }
}

fn draw_stats(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    px: u32,
    content: &ScreenContent<'_>,
) {
    let rows = [
        [
            (count_text(Some(content.likes)), "likes"),
            (count_text(Some(content.reposts)), "reposts"),
            (count_text(Some(content.replies)), "replies"),
        ],
        [
            (count_text(content.quotes), "quotes"),
            (count_text(content.bookmarks), "bookmarks"),
            (count_text(content.views), "views"),
        ],
    ];
    let col_w = (width / 3).max(1);
    let row_h = line_box(px) + 3;
    for (row_index, row) in rows.iter().enumerate() {
        let row_y = y + row_index as u32 * row_h;
        for (col_index, (value, label)) in row.iter().enumerate() {
            let col_x = x + col_index as u32 * col_w;
            let limit = col_x + col_w.saturating_sub(2);
            draw_text(img, &format!("{value} {label}"), col_x, row_y, px, 0, limit);
        }
    }
}

fn stats_block_height(px: u32) -> u32 {
    (line_box(px) + 3) * 2
}

fn count_text(value: Option<u64>) -> String {
    value.map(compact).unwrap_or_else(|| "n/a".to_string())
}

fn draw_text(
    img: &mut GrayImage,
    text: &str,
    x: u32,
    y: u32,
    px: u32,
    color: u8,
    limit: u32,
) {
    paint(img, bold(), text, x, y, px, color, limit);
}

fn draw_bold(
    img: &mut GrayImage,
    text: &str,
    x: u32,
    y: u32,
    px: u32,
    color: u8,
    limit: u32,
) {
    paint(img, bold(), text, x, y, px, color, limit);
}

/// Coverage at or above this becomes solid ink. Lower values stay the background,
/// so the e-ink panel does not pick up gray edges.
const INK: u8 = 128;

fn paint(
    img: &mut GrayImage,
    font: &Font,
    text: &str,
    x: u32,
    y: u32,
    px: u32,
    color: u8,
    limit: u32,
) {
    let size = px.max(1) as f32;
    let ascent = font
        .horizontal_line_metrics(size)
        .map(|metrics| metrics.ascent.round() as i32)
        .unwrap_or(px as i32);
    let baseline = y as i32 + ascent;
    let mut cursor = x as f32;
    let mut previous = None;
    for ch in text.chars() {
        if let Some(previous) = previous {
            cursor += font.horizontal_kern(previous, ch, size).unwrap_or(0.0);
        }
        if cursor >= limit as f32 {
            break;
        }
        let (metrics, bitmap) = font.rasterize(ch, size);
        let glyph_x = cursor as i32 + metrics.xmin;
        let glyph_top = baseline - metrics.ymin - metrics.height as i32;
        if metrics.width > 0 && metrics.height > 0 {
            for (index, coverage) in bitmap.iter().enumerate() {
                if *coverage < INK {
                    continue;
                }
                let col = (index % metrics.width) as i32;
                let row = (index / metrics.width) as i32;
                let pixel_x = glyph_x + col;
                let pixel_y = glyph_top + row;
                if pixel_x < 0
                    || pixel_y < 0
                    || (pixel_x as u32) >= limit
                    || (pixel_x as u32) >= img.width()
                    || (pixel_y as u32) >= img.height()
                {
                    continue;
                }
                img.put_pixel(pixel_x as u32, pixel_y as u32, Luma([color]));
            }
        }
        cursor += metrics.advance_width;
        previous = Some(ch);
    }
}

fn wrap(text: &str, max_width: u32, px: u32) -> Vec<String> {
    let max_width = max_width.max(1);
    let font = bold();
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            for piece in split_word(font, word, max_width, px) {
                if line.is_empty() {
                    line = piece;
                    continue;
                }
                let joined = format!("{line} {piece}");
                if text_width(font, &joined, px) <= max_width {
                    line = joined;
                } else {
                    lines.push(std::mem::take(&mut line));
                    line = piece;
                }
            }
        }
        if paragraph.is_empty() {
            lines.push(String::new());
        } else if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
    }
    lines
}

fn split_word(font: &Font, word: &str, max_width: u32, px: u32) -> Vec<String> {
    if text_width(font, word, px) <= max_width {
        return vec![word.to_string()];
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    for ch in word.chars() {
        let next = format!("{current}{ch}");
        if !current.is_empty() && text_width(font, &next, px) > max_width {
            parts.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// Characters of the post on the live 800×480 panel, link removed.
const POST_MAX_CHARS: usize = 270;

/// Drop links, then keep at most `POST_MAX_CHARS`. A longer post ends with `…`.
fn limit_post(text: &str) -> String {
    let plain = strip_links(text);
    if plain.chars().count() <= POST_MAX_CHARS {
        return plain;
    }
    let mut cut: String = plain.chars().take(POST_MAX_CHARS - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

fn strip_links(text: &str) -> String {
    text.split_whitespace()
        .filter(|word| !is_link(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_link(word: &str) -> bool {
    let trimmed = word.trim_matches(|ch: char| {
        matches!(ch, '.' | ',' | ';' | ':' | ')' | '(' | '"' | '\'' | '!' | '?')
    });
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || lower.contains("t.co/")
        || lower.starts_with("pic.x.com/")
        || lower.starts_with("x.com/")
}

fn heat_layout(hours: usize, width: u32, label_w: u32, row_min: u32) -> (u32, u32, u32, u32) {
    let plot_w = width.saturating_sub(label_w + 2);
    let slot = (plot_w / hours.max(1) as u32).max(1);
    let cell_size = slot.saturating_sub(2).clamp(4, 16);
    let row_h = (cell_size + 3).max(row_min);
    (label_w, slot, cell_size, row_h)
}

/// Today mark, then a gap, then the weekday, then a gap before the first cell.
const TODAY_MARK: u32 = 7;
const TODAY_MARK_PAD: u32 = 3;

fn heat_label_width(content: &ScreenContent<'_>, px: u32) -> u32 {
    let font = bold();
    let widest = content
        .heat_rows
        .iter()
        .map(|row| text_width(font, row.label, px))
        .max()
        .unwrap_or(0);
    let marked = widest + TODAY_MARK_PAD + TODAY_MARK + TODAY_MARK_PAD;
    marked.max(text_width(font, "00", px))
}

fn heatmap_height(content: &ScreenContent<'_>, width: u32, scale: u32) -> u32 {
    heat_metrics(content, width, scale)
        .map(|metrics| metrics.total)
        .unwrap_or(0)
}

struct HeatMetrics {
    title_h: u32,
    label_w: u32,
    slot: u32,
    cell: u32,
    row_h: u32,
    total: u32,
}

fn heat_metrics(content: &ScreenContent<'_>, width: u32, scale: u32) -> Option<HeatMetrics> {
    if content.heat_rows.is_empty() || content.heat_hours.is_empty() {
        return None;
    }
    let small = small_px(scale);
    let title_h = line_box(body_px(scale)) + 2;
    let label_w = heat_label_width(content, small).min(width / 3);
    let (_, slot, cell, row_h) = heat_layout(
        content.heat_hours.len(),
        width,
        label_w,
        line_box(small),
    );
    let total = title_h + row_h * content.heat_rows.len() as u32 + line_box(small) + 2;
    Some(HeatMetrics {
        title_h,
        label_w,
        slot,
        cell,
        row_h,
        total,
    })
}

fn draw_heatmap(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    scale: u32,
    content: &ScreenContent<'_>,
) {
    let hours = content.heat_hours;
    let rows = content.heat_rows;
    if hours.is_empty() || rows.is_empty() || width < 16 {
        return;
    }
    let Some(metrics) = heat_metrics(content, width, scale) else {
        return;
    };
    let limit = x + width;
    let small = small_px(scale);
    let title = match content.best_hour {
        Some((hour, gain)) => best_hour_title(hour, gain),
        None => "Best hour".to_string(),
    };
    let title_px = if text_width(bold(), &title, body_px(scale)) <= width {
        body_px(scale)
    } else {
        small_px(scale)
    };
    draw_text(img, &title, x, y, title_px, 0, limit);
    let grid_y = y + metrics.title_h;
    let (label_w, slot, cell_size, row_h) = (
        metrics.label_w,
        metrics.slot,
        metrics.cell,
        metrics.row_h,
    );
    let mut low = 0_i64;
    let mut high = 0_i64;
    for row in rows {
        for gain in row.gains.iter().flatten() {
            low = low.min(*gain);
            high = high.max(*gain);
        }
    }
    for (index, row) in rows.iter().enumerate() {
        let row_y = grid_y + index as u32 * row_h;
        let text_y = row_y + row_h.saturating_sub(line_box(small)) / 2;
        let cell_y = row_y + row_h.saturating_sub(cell_size) / 2;
        let text_x = x + TODAY_MARK + TODAY_MARK_PAD;
        draw_text(img, row.label, text_x, text_y, small, 0, x + label_w);
        if row.today {
            let mark_y = text_y + line_box(small).saturating_sub(TODAY_MARK) / 2;
            draw_today_mark(img, x, mark_y, TODAY_MARK);
        }
        for (col, gain) in row.gains.iter().enumerate().take(hours.len()) {
            let cx = x + label_w + col as u32 * slot;
            let level = gain.map(|gain| heat_level(gain, low, high));
            let best = content.best_hour.is_some_and(|(hour, best_gain)| {
                hours.get(col).copied() == Some(hour) && gain.is_some_and(|gain| gain == best_gain)
            });
            draw_heat_cell(img, cx, cell_y, cell_size, cell_size, level, best);
            // A missing hour is blank data. A measured zero stays a shade, with no digit.
            if gain.is_none() {
                draw_cell_zero(img, cx, cell_y, cell_size);
            }
        }
    }
    let label_y = grid_y + rows.len() as u32 * row_h;
    let hour_w = text_width(bold(), "00", small);
    let label_every = if slot >= hour_w + 2 { 1 } else { 2 };
    for (col, hour) in hours.iter().enumerate() {
        if col % label_every != 0 && content.best_hour.is_none_or(|(best, _)| best != *hour) {
            continue;
        }
        let text = format!("{hour:02}");
        let text_w = text_width(bold(), &text, small);
        let cx = x + label_w + col as u32 * slot;
        let text_x = cx + cell_size.saturating_sub(text_w) / 2;
        draw_text(img, &text, text_x, label_y, small, 0, limit);
    }
}

/// Right-pointing pointer for today's row. Each row is a solid run, so the edge stays a step instead of a speckled diagonal.
fn draw_today_mark(img: &mut GrayImage, x: u32, y: u32, size: u32) {
    let half = size / 2;
    for row in 0..size {
        let from_mid = (row as i32 - half as i32).unsigned_abs();
        let width = half.saturating_sub(from_mid) + 1;
        fill_rect(img, x as i32, y as i32 + row as i32, width as i32, 1, 0);
    }
}

/// A tiny 0 centered in a missing cell. Skipped when the cell is too small to hold it.
fn draw_cell_zero(img: &mut GrayImage, x: u32, y: u32, cell: u32) {
    let inset = 2;
    if cell <= inset * 2 {
        return;
    }
    let room = cell - inset * 2;
    let mut px = room.min(10).max(1);
    while px > 1 && (text_width(bold(), "0", px) > room || line_box(px) > room) {
        px -= 1;
    }
    if text_width(bold(), "0", px) > room || line_box(px) > room {
        return;
    }
    let text_w = text_width(bold(), "0", px);
    let text_h = line_box(px);
    let text_x = x + (cell.saturating_sub(text_w) / 2);
    let text_y = y + (cell.saturating_sub(text_h) / 2);
    draw_text(img, "0", text_x, text_y, px, 0, x + cell);
}

fn heat_level(gain: i64, low: i64, high: i64) -> u8 {
    if high <= low {
        return if gain > 0 { 8 } else { 0 };
    }
    ((gain - low) * 8 / (high - low)).clamp(0, 8) as u8
}

fn draw_heat_cell(
    img: &mut GrayImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    level: Option<u8>,
    best: bool,
) {
    // 4x4 Bayer matrix, values 0 through 15.
    const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    fill_rect(img, x as i32, y as i32, width as i32, 1, 0);
    fill_rect(img, x as i32, (y + height.saturating_sub(1)) as i32, width as i32, 1, 0);
    fill_rect(img, x as i32, y as i32, 1, height as i32, 0);
    fill_rect(img, (x + width.saturating_sub(1)) as i32, y as i32, 1, height as i32, 0);
    if let Some(level) = level {
        let threshold = level.saturating_mul(2);
        for py in 1..height.saturating_sub(1) {
            for px in 1..width.saturating_sub(1) {
                let bayer = BAYER[((py as usize % 4) * 4) + (px as usize % 4)];
                if bayer < threshold {
                    let dx = x + px;
                    let dy = y + py;
                    if dx < img.width() && dy < img.height() {
                        img.put_pixel(dx, dy, Luma([0]));
                    }
                }
            }
        }
    }
    if best {
        fill_rect(img, x as i32, y as i32, width as i32, 2, 0);
        fill_rect(img, x as i32, (y + height.saturating_sub(2)) as i32, width as i32, 2, 0);
        fill_rect(img, x as i32, y as i32, 2, height as i32, 0);
        fill_rect(img, (x + width.saturating_sub(2)) as i32, y as i32, 2, height as i32, 0);
    }
}

fn fill_rect(img: &mut GrayImage, x: i32, y: i32, width: i32, height: i32, value: u8) {
    let (img_w, img_h) = img.dimensions();
    for py in y..y.saturating_add(height) {
        for px in x..x.saturating_add(width) {
            if px >= 0 && py >= 0 && (px as u32) < img_w && (py as u32) < img_h {
                img.put_pixel(px as u32, py as u32, Luma([value]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content<'a>(hourly: &'a [i64], daily: &'a [i64], labels: &'a [&'a str]) -> ScreenContent<'a> {
        const HOURS: [&str; 4] = ["08", "09", "10", "11"];
        ScreenContent {
            account_name: "Example Name",
            username: "example",
            followers: 5126,
            following: 39,
            posts: 549,
            lists: Some(12),
            post_text: "A short post about what worked.",
            post_time: "2026-12-08 08:00",
            likes: 83,
            reposts: 5,
            replies: 10,
            quotes: Some(2),
            bookmarks: Some(4),
            views: Some(1500),
            updated: "",
            heat_hours: &[],
            heat_rows: &[],
            best_hour: None,
            hourly,
            hourly_labels: &HOURS[..hourly.len()],
            daily,
            daily_labels: labels,
        }
    }

    #[test]
    fn best_hour_reads_as_clock_and_gain() {
        assert_eq!(best_hour_title(11, 12), "Best hour: 11am +12 followers");
        assert_eq!(best_hour_title(15, 24), "Best hour: 3pm +24 followers");
        assert_eq!(best_hour_title(0, -2), "Best hour: 12am -2 followers");
    }

    #[test]
    fn charts_change_the_png_and_stay_small() {
        let empty = render_png(&content(&[], &[], &[]), 800, 480);
        let hourly = [1, 3, -2, 4];
        let daily = [10, -3, 8];
        let labels = ["Mon", "Tue", "Wed"];
        let filled = render_png(&content(&hourly, &daily, &labels), 800, 480);
        assert_ne!(empty, filled);
        assert!(filled.len() <= 90_000, "png is {} bytes", filled.len());
        let image = image::load_from_memory(&filled).unwrap();
        assert_eq!((image.width(), image.height()), (800, 480));
    }

    #[test]
    fn strips_the_post_link() {
        assert_eq!(
            strip_links("Feminism apparently hates this? https://t.co/mkYU12jvQZ"),
            "Feminism apparently hates this?"
        );
        assert_eq!(strip_links("See pic.x.com/abc and stay."), "See and stay.");
    }

    #[test]
    fn best_hour_heatmap_changes_the_post_side() {
        let hourly = [1, 3, -2, 4];
        let labels = ["Mon", "Tue", "Wed"];
        let plain = content(&hourly, &[], &labels);
        let without = render_png(&plain, 800, 480);
        let hours = [9_u32, 10, 11];
        let gains = [Some(4_i64), Some(12), Some(10)];
        let row = HeatRow {
            label: "Tue",
            gains: &gains,
            today: false,
        };
        let rows = [row];
        let mut with_heat = content(&hourly, &[], &labels);
        with_heat.heat_hours = &hours;
        with_heat.heat_rows = &rows;
        with_heat.best_hour = Some((10, 12));
        let png = render_png(&with_heat, 800, 480);
        assert_ne!(without, png);
        assert!(png.len() <= 90_000, "png is {} bytes", png.len());
    }

    #[test]
    fn long_post_ends_with_an_ellipsis() {
        assert_eq!(limit_post("A short post."), "A short post.");
        assert_eq!(
            limit_post("See https://t.co/abc please."),
            "See please."
        );
        let long = "word ".repeat(80);
        let limited = limit_post(&long);
        assert_eq!(limited.chars().count(), POST_MAX_CHARS);
        assert!(limited.ends_with('…'));
        assert!(!limited.contains("http"));
    }
}

pub fn compact(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}
