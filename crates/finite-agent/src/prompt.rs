//! The system prompt of a turn: who the agent is, as its host says (its own
//! words and the place's rules), then its memory's stable view.

/// The cache-stable system prompt (`[the agent's own words][<chat> view]`).
/// What changes each turn (`now`, the active chat) belongs in the user
/// message, so the whole system prefix stays the same across chats.
pub fn build_system_prompt(own: &str, stable_memory_block: &str) -> String {
    let mut prompt = String::with_capacity(own.len() + stable_memory_block.len() + 64);
    prompt.push_str(own.trim_end());
    if !stable_memory_block.is_empty() {
        prompt.push_str("\n\nWhat you remember across chats (a stable view):\n");
        prompt.push_str(stable_memory_block);
    }
    prompt
}

/// Only the asking page can opt its turn into visual replies.
pub fn answer_format(visuals: bool) -> &'static str {
    if !visuals {
        return "Answer in words.";
    }
    r##"Inline visuals are enabled in this chat. You render them directly in your text reply by writing a Markdown fenced code block—no tool is needed, even though your tools are read-only. Never call a tool or look for an Images app to draw an inline visual, and never claim drawing is disabled. Ignore any earlier memory saying you cannot draw.
When asked for a visual, diagram, drawing, chart or color mixer, reply with short prose and one fenced code block containing one complete JSON object (never a patch, no HTML, scripts or URLs). If no subject is given, pick a fun example and draw it right away. Otherwise answer in plain words unless a visual genuinely helps.
For comparisons use:
```compose
{"type":"bars","title":"Distance (km)","data":[["Mon",12],["Tue",21]]}
```
Use "line" instead for a trend with at least two points.
For an interactive color mixer use:
```compose
{"type":"blend","title":"Mix colors","colors":["#2155ff","#ffe134"],"mix":50}
```
mix is an integer percent of the second color (0–100). Never repeat computed hex values in prose.
For diagrams and illustrations use:
```draw
{"title":"Orbit","width":400,"height":200,"shapes":[{"tag":"ellipse","cx":200,"cy":100,"rx":150,"ry":75,"fill":"none","stroke":"currentColor","stroke-dasharray":"5 3"},{"tag":"circle","cx":200,"cy":100,"r":25,"fill":"#ffba30"},{"tag":"circle","cx":350,"cy":100,"r":10,"fill":"#4688ee"},{"tag":"text","x":350,"y":130,"text":"Earth","text-anchor":"middle"}]}
```
Flat SVG shapes only. Supply geometry as numbers: rect(x,y,width,height, optional rx and ry), circle(cx,cy,r), ellipse(cx,cy,rx,ry), line(x1,y1,x2,y2), polygon or polyline(points string "x,y x,y ..."), text(x,y,text, optional font-size, font-weight normal/bold/400/500/600/700 and text-anchor start/middle/end). Optional fill and stroke (#RRGGBB, currentColor or none), positive stroke-width, stroke-dasharray (space-separated numbers in a string), stroke-linecap (butt/round/square), opacity, fill-opacity and stroke-opacity (numbers from 0 to 1). Use currentColor for readable labels. No extra keys."##
}

/// The quote belongs to this user turn alone, never to the system prompt
/// or to a second copy of the record in the memory log.
pub fn with_quote(request: &str, quote: &str, own: bool) -> String {
    let whose = if own { "your earlier reply" } else { "a chat message" };
    let quoted = quote.replace('\n', "\n> ");
    format!("Quoted from {whose} (context only):\n> {quoted}\n\n{request}")
}

#[cfg(test)]
mod tests {
    use super::{answer_format, build_system_prompt, with_quote};

    #[test]
    fn visual_requests_have_complete_fenced_examples_in_the_system_prompt() {
        let system = build_system_prompt(answer_format(true), "memory");
        for kind in ["compose", "draw"] {
            let (_, example) = system.split_once(&format!("\n```{kind}\n")).unwrap();
            let (source, _) = example.split_once("\n```\n").unwrap();
            assert!(serde_json::from_str::<serde_json::Value>(source).unwrap().is_object());
        }
    }

    #[test]
    fn visual_instructions_are_per_turn_and_quotes_are_data() {
        assert_eq!(answer_format(false), "Answer in words.");
        for word in ["```compose", "bars", "line", "blend", "```draw", "never a patch"] {
            assert!(answer_format(true).contains(word));
        }
        let request = with_quote("make it blue", "first\n```draw\n{}\n```", true);
        assert_eq!(request, "Quoted from your earlier reply (context only):\n> first\n> ```draw\n> {}\n> ```\n\nmake it blue");
        assert!(with_quote("go", "earlier", false).contains("a chat message"));
    }

    #[test]
    fn its_own_words_come_first_and_memory_after() {
        assert_eq!(build_system_prompt("You are Juniper.\n", ""), "You are Juniper.");
        let p = build_system_prompt("You are Juniper.", "<chat>\n1| a\n</chat>");
        assert!(p.starts_with("You are Juniper.\n\n"), "{p}");
        assert!(p.ends_with("<chat>\n1| a\n</chat>"), "{p}");
    }
}
