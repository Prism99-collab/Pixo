//! A streamed chat answer, put together as its pieces arrive: the three providers speak the same format (server-
//! sent events carrying OpenAI-style chunks). Bytes come in any cut (the middle of a line, of a JSON object, of a
//! UTF-8 character): only whole lines are read, and nothing but the answer so far is held in memory.

use serde_json::Value;
use std::collections::BTreeMap;

/// One tool call the AI asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The arguments, as the JSON text the model wrote.
    pub args: String,
    /// What the provider attached to the call and wants back with it (Gemini's thought signature).
    pub extra: Option<Value>,
}

#[derive(Default)]
pub(crate) struct Assembler {
    /// Google's stream: its thinking comes in the text, between <thought> marks.
    pub gemini: bool,
    line: Vec<u8>,
    /// What came before any "data:" line (an error page isn't a stream): kept, up to a size, to explain a refusal.
    pub raw: Vec<u8>,
    pub saw_data: bool,
    pub text: String,
    calls: BTreeMap<i64, ToolCall>,
    pub model: Option<String>,
    pub tokens: i64,
    /// The provider's own meter, as it last sent it (it grows as it writes: the last one counts).
    pub usage: Option<Value>,
    /// The `error` object a provider sent in the middle of a stream.
    pub error: Option<Value>,
    pub done: bool,
}

/// Both streamed and ordinary completions can report only the component
/// counts. Cached tokens are part of the prompt, never added a second time.
pub(crate) fn total_tokens(meter: &Value) -> Option<i64> {
    let positive = |n: &i64| *n > 0;
    meter.get("total_tokens").and_then(Value::as_i64).filter(positive).or_else(|| {
        let input = meter.get("prompt_tokens")?.as_i64()?;
        let output = meter.get("completion_tokens")?.as_i64()?;
        input.checked_add(output).filter(positive)
    })
}

impl Assembler {
    pub fn new(gemini: bool) -> Assembler {
        Assembler { gemini, ..Default::default() }
    }

    /// Takes the next bytes. `false`: the stream is over (its end mark, or an error in it): stop reading.
    pub fn feed(&mut self, chunk: &[u8], on_text: &dyn Fn(&str), on_thinking: &dyn Fn()) -> bool {
        if !self.saw_data && self.raw.len() < 256 * 1024 {
            self.raw.extend_from_slice(chunk);
        }
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = std::mem::take(&mut self.line);
            self.read_line(&String::from_utf8_lossy(&line), on_text, on_thinking);
            if self.done {
                return false;
            }
        }
        true
    }

    fn read_line(&mut self, line: &str, on_text: &dyn Fn(&str), on_thinking: &dyn Fn()) {
        let line = line.strip_suffix('\r').unwrap_or(line);
        // (empty lines, and keep-alive comments: ": OPENROUTER PROCESSING")
        let Some(data) = line.strip_prefix("data:") else { return };
        if !self.saw_data {
            self.saw_data = true;
            self.raw = Vec::new();
        }
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return;
        }
        let Ok(node) = serde_json::from_str::<Value>(data) else { return };
        if let Some(e) = node.get("error").filter(|e| e.is_object()) {
            self.error = Some(e.clone());
            self.done = true;
            return;
        }
        if self.model.is_none() {
            self.model = node.get("model").and_then(Value::as_str).map(str::to_string);
        }
        let meters = [node.get("usage"), node.get("x_groq").and_then(|x| x.get("usage"))];
        if let Some((meter, total)) = meters.into_iter().flatten().find_map(|m| total_tokens(m).map(|n| (m, n))) {
            self.tokens = total;
            self.usage = Some(meter.clone());
        }
        let Some(delta) = node.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("delta")).filter(|d| !d.is_null()) else { return };
        let words = |name: &str| delta.get(name).and_then(Value::as_str).filter(|s| !s.is_empty());
        if let Some(piece) = words("content") {
            self.text.push_str(piece);
            on_text(piece);
        } else if words("reasoning").or_else(|| words("reasoning_content")).is_some() {
            on_thinking();
        }
        if self.gemini && self.text.contains("<thought>") && !self.text.contains("</thought>") {
            on_thinking();
        }
        for tc in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten().filter(|tc| !tc.is_null()) {
            let index = tc.get("index").and_then(Value::as_i64).unwrap_or(self.calls.len() as i64);
            let call = self.calls.entry(index).or_default();
            let text = |v: Option<&Value>| crate::util::text_of(v);
            let function = tc.get("function");
            let (id, name, args) = (text(tc.get("id")), text(function.and_then(|f| f.get("name"))), text(function.and_then(|f| f.get("arguments"))));
            if !id.is_empty() {
                call.id = id;
            }
            if !name.is_empty() {
                call.name = name;
            }
            call.args.push_str(&args);
            if let Some(extra) = tc.get("extra_content").filter(|e| !e.is_null()) {
                call.extra = Some(extra.clone());
            }
        }
    }

    /// The calls asked for, in their order: one without an id gets one, one without a name isn't a call.
    pub fn calls(&mut self) -> Vec<ToolCall> {
        std::mem::take(&mut self.calls)
            .into_values()
            .enumerate()
            .map(|(n, mut call)| {
                if call.id.is_empty() {
                    let seed = format!("{} {} {n} {}", pixo_core::time::tick_ms(), pixo_core::time::now_unix(), call.name);
                    call.id = format!("call_{}", crate::util::hex_upper(&crate::util::sha256(seed.as_bytes())[..6]).to_lowercase());
                }
                call
            })
            .filter(|call| !call.name.is_empty())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A stream as OpenRouter sends it: a keep-alive comment, text in pieces (an accent, an emoji), a tool call
    /// whose arguments come in three parts, the meter, the end mark.
    const STREAM: &str = concat!(
        ": OPENROUTER PROCESSING\n\n",
        "data: {\"id\":\"gen-1\",\"model\":\"google/gemma-4-31b-it:free\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
        "data: {\"model\":\"other\",\"choices\":[{\"delta\":{\"content\":\"Voilà \"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\"hmm\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"l'été 🌞\"}}]}\n\n",
        "data: not json at all\n\n",
        "event: ping\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"type\":\"function\",\"function\":{\"name\":\"open\",\"arguments\":\"{\\\"tar\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"get\\\":\\\"note\"}},{\"index\":1,\"function\":{\"name\":\"see_screen\",\"arguments\":\"{}\"},\"extra_content\":{\"google\":{\"thought_signature\":\"sig\"}}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"pad\\\"}\"}},{\"index\":2,\"function\":{\"arguments\":\"{}\"}}]}}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\n",
        "data: [DONE]\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"after the end\"}}]}\n\n",
    );

    fn run(cut: usize) -> (Assembler, String, u32) {
        let (said, thought) = (RefCell::new(String::new()), Cell::new(0));
        let mut a = Assembler::default();
        for chunk in STREAM.as_bytes().chunks(cut) {
            if !a.feed(chunk, &|piece| said.borrow_mut().push_str(piece), &|| thought.set(thought.get() + 1)) {
                break;
            }
        }
        (a, said.into_inner(), thought.get())
    }

    #[test]
    fn groq_partial_usage_does_not_hide_provider_totals() {
        let mut a = Assembler::new(false);
        a.feed(b"data: {\"usage\":{},\"x_groq\":{\"usage\":{\"prompt_tokens\":20,\"completion_tokens\":7}}}\n", &|_| {}, &|| {});
        assert_eq!(a.tokens, 27);
    }

    #[test]
    fn any_cut_gives_the_same_answer() {
        // one byte at a time cuts every line, every JSON object and every multi-byte character in two
        for cut in [1, 2, 3, 5, 7, 16, 64, 1000, STREAM.len()] {
            let (mut a, said, thought) = run(cut);
            assert_eq!(a.text, "Voilà l'été 🌞", "cut {cut}");
            assert_eq!(said, a.text);
            assert_eq!(thought, 1);
            assert_eq!((a.model.as_deref(), a.tokens, a.done), (Some("google/gemma-4-31b-it:free"), 15, true));
            assert_eq!(a.usage.as_ref().and_then(|u| u["prompt_tokens"].as_i64()), Some(10));
            assert!(a.error.is_none() && a.saw_data && a.raw.is_empty());
            let calls = a.calls();
            assert_eq!(calls.len(), 2, "a call with no name isn't one");
            assert_eq!((calls[0].id.as_str(), calls[0].name.as_str(), calls[0].args.as_str(), &calls[0].extra), ("call_a", "open", "{\"target\":\"notepad\"}", &None));
            assert_eq!((calls[1].name.as_str(), calls[1].args.as_str()), ("see_screen", "{}"));
            assert!(calls[1].id.starts_with("call_") && calls[1].id.len() == 17);
            assert_eq!(calls[1].extra.as_ref().map(|e| e["google"]["thought_signature"] == "sig"), Some(true));
        }
    }

    #[test]
    fn an_error_in_the_stream_ends_it() {
        let mut a = Assembler::default();
        let go = a.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hal\"}}]}\n\ndata: {\"error\":{\"code\":429,\"message\":\"slow down\"}}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"more\"}}]}\n\n", &|_| {}, &|| {});
        assert!(!go && a.done);
        assert_eq!((a.text.as_str(), a.error.as_ref().map(|e| e["code"].as_i64())), ("Hal", Some(Some(429))));
    }

    #[test]
    fn an_error_page_is_kept_and_thoughts_are_seen() {
        let mut a = Assembler::default();
        assert!(a.feed(b"{\"error\":{\"code\":401,", &|_| {}, &|| {}));
        assert!(a.feed(b"\"message\":\"bad key\"}}", &|_| {}, &|| {}));
        assert!(!a.saw_data && a.text.is_empty());
        assert_eq!(String::from_utf8_lossy(&a.raw), "{\"error\":{\"code\":401,\"message\":\"bad key\"}}");

        let thought = Cell::new(0);
        let mut g = Assembler { gemini: true, ..Default::default() };
        g.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"<thought>let me\"}}]}\n", &|_| {}, &|| thought.set(thought.get() + 1));
        g.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\" see</thought>Hi\"}}],\"x_groq\":{\"usage\":{\"total_tokens\":7}}}\n", &|_| {}, &|| thought.set(thought.get() + 1));
        assert_eq!((thought.get(), g.tokens, g.done), (1, 7, false));
        // two calls with no index are two calls
        g.feed(b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"x\",\"function\":{\"name\":\"a\",\"arguments\":\"{}\"}},{\"id\":\"y\",\"function\":{\"name\":\"b\",\"arguments\":\"{}\"}}]}}]}\n", &|_| {}, &|| {});
        assert_eq!(g.calls().iter().map(|c| c.name.clone()).collect::<Vec<_>>(), ["a", "b"]);
    }
}
