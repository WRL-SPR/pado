//! Fill-in-the-middle providers: the code before and after the cursor goes, what belongs between
//! comes back. llama.cpp's own `/infill`, and the OpenAI-compatible `/v1/completions` that
//! Ollama, LM Studio and vLLM serve.
use crate::i18n;
use std::time::Duration;
use serde_json::{Value, json};
use super::provider::{CancelToken, CompletionKind, CompletionProvider, CompletionReply, CompletionReq, Failure};

/// A line completion is worth nothing after this: the user has typed on.
const TIMEOUT: Duration = Duration::from_secs(3);

/// One line stops at the line's end. Several stop at the first empty line, where a block usually
/// ends, and are cut to the number asked for when the answer is read.
fn stops(lines: usize) -> (u32, &'static [&'static str]) {
    if lines > 1 { (192, &["\n\n", "\r\n\r\n"]) } else { (64, &["\n", "\r"]) }
}

pub struct Infill {
    pub url: String,
}

impl CompletionProvider for Infill {
    fn label(&self) -> String {
        super::provider::Link { kind: super::provider::Kind::Infill, url: self.url.clone(), model: String::new() }.label()
    }
    fn remote(&self) -> bool {
        reqwest::Url::parse(&self.url).map_or(true, |u| !super::local(&u))
    }
    fn complete(&self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure> {
        let (most, stop) = stops(req.lines);
        let mut body = json!({"input_prefix": req.prefix, "input_suffix": req.suffix, "n_predict": most, "temperature": 0, "stream": false, "stop": stop});
        // Other files' pieces go apart from the prefix and suffix, the way llama.cpp's /infill takes them.
        if !req.extra.is_empty() {
            body["input_extra"] = req.extra.iter().map(|(filename, text)| json!({"filename": filename, "text": text})).collect();
        }
        let value = super::provider::post(&self.url, &body, None, TIMEOUT, cancel)?;
        let text = value.get("content").and_then(Value::as_str).ok_or(Failure::Other(i18n::t("ai.no_code").into()))?;
        Ok(CompletionReply { text: text.to_string(), kind: CompletionKind::Insert })
    }
}

/// `/v1/completions` with `suffix`: the server puts the model's own fill-in-the-middle marks
/// around the two. Other files' pieces have no place of their own there and are not sent.
pub struct OpenAi {
    pub url: String,
    pub model: String,
}

impl CompletionProvider for OpenAi {
    fn label(&self) -> String {
        super::provider::Link { kind: super::provider::Kind::OpenAi, url: self.url.clone(), model: self.model.clone() }.label()
    }
    fn remote(&self) -> bool {
        reqwest::Url::parse(&self.url).map_or(true, |u| !super::local(&u))
    }
    fn complete(&self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure> {
        let (most, stop) = stops(req.lines);
        let text = super::provider::raw_completion(&self.url, &self.model, &req.prefix, Some(&req.suffix), most, stop, TIMEOUT, cancel)?;
        Ok(CompletionReply { text, kind: CompletionKind::Insert })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::server;

    #[test]
    fn an_openai_compatible_server_gets_prefix_suffix_and_model() {
        let (url, server) = server(json!({"choices":[{"text":"값 + 1)\nmore"}]}).to_string(), 200);
        let url = url.replace("/provider", "/v1/completions");
        let p = OpenAi { url, model: "qwen2.5-coder:1.5b-base".into() };
        let reply = p.complete(&CompletionReq { prefix: "let 합 = add(".into(), suffix: ")".into(), lines: 1, ..Default::default() }, &CancelToken::default()).unwrap();
        assert_eq!(reply, CompletionReply { text: "값 + 1)\nmore".into(), kind: CompletionKind::Insert });
        let body = server.join().unwrap();
        assert_eq!(body["model"], "qwen2.5-coder:1.5b-base");
        assert_eq!(body["prompt"], "let 합 = add(");
        assert_eq!(body["suffix"], ")");
        assert_eq!(body["max_tokens"], 64);
        assert_eq!(body["stop"][0], "\n");
    }

    #[test]
    fn too_many_requests_is_a_limit_with_its_wait() {
        let (url, server) = super::super::tests::server_with("{}".into(), 429, "Retry-After: 120\r\n");
        let p = Infill { url };
        assert_eq!(p.complete(&CompletionReq::default(), &CancelToken::default()).unwrap_err(), Failure::Limited(Some(Duration::from_secs(120))));
        server.join().unwrap();
    }
}
