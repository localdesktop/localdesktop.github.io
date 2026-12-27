//! Text with headings, lists and such, as extensions of search write it.

use egui::{
    text::{LayoutJob, TextFormat},
    FontId, Ui,
};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use super::theme;

/// Links and pictures are only their words.
pub fn layout(ui: &Ui, text: &str) -> LayoutJob {
    let palette = theme::palette(ui.visuals());
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let (mut bold, mut italics, mut heading, mut code) = (0, 0, false, false);
    // The next numbers of the lists it is in, if they have some.
    let mut lists: Vec<Option<u64>> = Vec::new();
    for event in Parser::new(text) {
        let mut format = TextFormat::simple(theme::font(), palette.text);
        format.italics = italics > 0;
        if heading {
            format.font_id = theme::bold(theme::font().size * 1.2);
        } else if bold > 0 {
            format.font_id = theme::bold_font();
        }
        if code || matches!(event, Event::Code(_)) {
            format.font_id = FontId::monospace(format.font_id.size);
            format.background = palette.soft;
        }
        let gap = |job: &mut LayoutJob, lines: usize| {
            let there = job.text.chars().rev().take_while(|it| *it == '\n').count();
            if !job.text.is_empty() {
                job.append(
                    &"\n".repeat(lines.saturating_sub(there)),
                    0.0,
                    format.clone(),
                );
            }
        };
        match event {
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                job.append(&text, 0.0, format);
            }
            Event::SoftBreak => job.append(" ", 0.0, format),
            Event::HardBreak => job.append("\n", 0.0, format),
            Event::Rule => gap(&mut job, 2),
            Event::Start(tag) => match tag {
                Tag::Strong => bold += 1,
                Tag::Emphasis => italics += 1,
                Tag::Paragraph if lists.is_empty() => gap(&mut job, 2),
                Tag::CodeBlock(_) => {
                    gap(&mut job, 2);
                    code = true;
                }
                Tag::Heading { .. } => {
                    gap(&mut job, 2);
                    heading = true;
                }
                Tag::List(first) => {
                    gap(&mut job, if lists.is_empty() { 2 } else { 1 });
                    lists.push(first);
                }
                Tag::Item => {
                    gap(&mut job, 1);
                    let mark = match lists.last_mut() {
                        Some(Some(number)) => {
                            *number += 1;
                            format!("{}. ", *number - 1)
                        }
                        _ => "• ".into(),
                    };
                    let indent = 16.0 * lists.len().saturating_sub(1) as f32;
                    job.append(&mark, indent, format);
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Strong => bold -= 1,
                TagEnd::Emphasis => italics -= 1,
                TagEnd::Heading(_) => heading = false,
                TagEnd::CodeBlock => code = false,
                TagEnd::List(_) => _ = lists.pop(),
                _ => {}
            },
            _ => {}
        }
    }
    job
}
