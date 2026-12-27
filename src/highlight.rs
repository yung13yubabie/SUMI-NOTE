//! Light Markdown highlighting for the editor: bigger headings, coloured
//! links, monospace code. Every byte of the text is laid out exactly once.

use eframe::egui::{self, text::LayoutJob, Color32, FontId, TextFormat};

pub struct Palette {
    pub text: Color32,
    pub weak: Color32,
    pub strong: Color32,
    pub link: Color32,
    pub code_bg: Color32,
    pub code: Color32,
}

impl Palette {
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        Palette {
            text: v.text_color(),
            weak: v.weak_text_color(),
            strong: v.strong_text_color(),
            link: v.hyperlink_color,
            code_bg: v.faint_bg_color,
            code: if v.dark_mode { Color32::from_rgb(0xE6, 0xB4, 0x73) } else { Color32::from_rgb(0xA0, 0x4A, 0x1C) },
        }
    }
}

fn fmt(font: FontId, color: Color32) -> TextFormat {
    TextFormat { font_id: font, color, ..Default::default() }
}

pub fn layout(text: &str, size: f32, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let body = FontId::proportional(size);
    let mono = FontId::monospace(size * 0.92);
    let mut in_fence: Option<(u8, usize)> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let tb = trimmed.as_bytes();
        let fence = if !tb.is_empty() && (tb[0] == b'`' || tb[0] == b'~') {
            let n = tb.iter().take_while(|&&x| x == tb[0]).count();
            if n >= 3 { Some((tb[0], n)) } else { None }
        } else {
            None
        };
        if in_fence.is_some() || fence.is_some() {
            let mut f = fmt(mono.clone(), p.code);
            f.background = p.code_bg;
            job.append(line, 0.0, f);
            match (in_fence, fence) {
                (None, Some(f)) => in_fence = Some(f),
                (Some((c, n)), Some((c2, n2))) if c == c2 && n2 >= n && trimmed.trim_end().bytes().all(|x| x == c) => in_fence = None,
                _ => {}
            }
            continue;
        }
        // Headings
        let hashes = tb.iter().take_while(|&&b| b == b'#').count();
        if (1..=6).contains(&hashes) && line.len() - trimmed.len() <= 3 && (tb.len() == hashes || tb[hashes] == b' ' || tb[hashes] == b'\n' || tb[hashes] == b'\r') {
            let scale = [1.6, 1.4, 1.25, 1.12, 1.05, 1.0][hashes - 1];
            let font = FontId::proportional(size * scale);
            inline(&mut job, line, font, p.strong, p, &mono);
            continue;
        }
        if trimmed.starts_with('>') {
            inline(&mut job, line, body.clone(), p.weak, p, &mono);
            continue;
        }
        inline(&mut job, line, body.clone(), p.text, p, &mono);
    }
    job
}

/// Lay out one non-code line, colouring `[[links]]`, `[text](url)` and `inline code`.
fn inline(job: &mut LayoutJob, line: &str, font: FontId, color: Color32, p: &Palette, mono: &FontId) {
    let b = line.as_bytes();
    let mut i = 0;
    let mut plain_start = 0;
    let flush = |job: &mut LayoutJob, from: usize, to: usize| {
        if to > from {
            job.append(&line[from..to], 0.0, fmt(font.clone(), color));
        }
    };
    while i < b.len() {
        if b[i] == b'`' {
            let run = b[i..].iter().take_while(|&&x| x == b'`').count();
            if let Some(rel) = find_run(&b[i + run..], run) {
                let end = i + run + rel + run;
                flush(job, plain_start, i);
                let mut f = fmt(mono.clone(), p.code);
                f.background = p.code_bg;
                job.append(&line[i..end], 0.0, f);
                i = end;
                plain_start = i;
                continue;
            }
            i += run;
            continue;
        }
        if b[i] == b'[' && b.get(i + 1) == Some(&b'[') {
            if let Some(close) = line[i + 2..].find("]]") {
                let inner = &line[i + 2..i + 2 + close];
                if !inner.contains('[') && !inner.contains('\n') && !inner.is_empty() {
                    let start = if i > 0 && b[i - 1] == b'!' { i - 1 } else { i };
                    let end = i + 2 + close + 2;
                    flush(job, plain_start, start);
                    let mut f = fmt(font.clone(), p.link);
                    f.underline = egui::Stroke::new(1.0, p.link.gamma_multiply(0.5));
                    job.append(&line[start..end], 0.0, f);
                    i = end;
                    plain_start = i;
                    continue;
                }
            }
        }
        if b[i] == b'[' {
            // [text](dest)
            if let Some(cb) = line[i + 1..].find("](") {
                let text_end = i + 1 + cb;
                if !line[i + 1..text_end].contains('\n') {
                    if let Some(pe) = line[text_end + 2..].find(')') {
                        let end = text_end + 2 + pe + 1;
                        let start = if i > 0 && b[i - 1] == b'!' { i - 1 } else { i };
                        flush(job, plain_start, start);
                        job.append(&line[start..end], 0.0, fmt(font.clone(), p.link));
                        i = end;
                        plain_start = i;
                        continue;
                    }
                }
            }
        }
        // advance one UTF-8 char
        i += utf8_len(b[i]);
    }
    flush(job, plain_start, b.len());
}

fn find_run(b: &[u8], run: usize) -> Option<usize> {
    let mut j = 0;
    while j < b.len() {
        if b[j] == b'\n' {
            return None;
        }
        if b[j] == b'`' {
            let r = b[j..].iter().take_while(|&&x| x == b'`').count();
            if r == run {
                return Some(j);
            }
            j += r;
        } else {
            j += 1;
        }
    }
    None
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_every_byte() {
        let p = Palette {
            text: Color32::WHITE,
            weak: Color32::GRAY,
            strong: Color32::WHITE,
            link: Color32::BLUE,
            code_bg: Color32::BLACK,
            code: Color32::YELLOW,
        };
        let t = "# 標題\n內文 [[連結|別名]] 與 `code` 和 [a](b.md) ![[圖.png]]\n```rust\nfn x() {}\n```\n> 引言\n未閉合 [[ 與 ` 和 [x](";
        let job = layout(t, 16.0, &p);
        assert_eq!(job.text, t);
        let covered: usize = job.sections.iter().map(|s| s.byte_range.end.0 - s.byte_range.start.0).sum();
        assert_eq!(covered, t.len());
    }
}
