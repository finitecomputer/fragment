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

#[cfg(test)]
mod tests {
    use super::build_system_prompt;

    #[test]
    fn its_own_words_come_first_and_memory_after() {
        assert_eq!(build_system_prompt("You are Juniper.\n", ""), "You are Juniper.");
        let p = build_system_prompt("You are Juniper.", "<chat>\n1| a\n</chat>");
        assert!(p.starts_with("You are Juniper.\n\n"), "{p}");
        assert!(p.ends_with("<chat>\n1| a\n</chat>"), "{p}");
    }
}
