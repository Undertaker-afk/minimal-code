use futures_util::StreamExt;
use mc_llm::{ContentBlock, Message, OpenAiCompatibleProvider, Provider, Request, Tool};
use serde_json::json;

#[tokio::main]
async fn main() {
    let (Some(base_url), Some(api_key), Some(model)) = (
        std::env::var("MC_SMOKE_BASE_URL").ok(),
        std::env::var("MC_SMOKE_API_KEY").ok(),
        std::env::var("MC_SMOKE_MODEL").ok(),
    ) else {
        eprintln!("smoke skipped: set MC_SMOKE_BASE_URL, MC_SMOKE_API_KEY, and MC_SMOKE_MODEL");
        return;
    };

    let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let provider = OpenAiCompatibleProvider::new(endpoint, Some(api_key));
    let request = Request {
        model,
        system: vec![ContentBlock::Text(
            "Call the ping tool exactly once with message set to hello.".into(),
        )],
        tools: vec![Tool {
            name: "ping".into(),
            description: "Return a short acknowledgement.".into(),
            schema: json!({"type":"object","properties":{"message":{"type":"string"}},"required":["message"],"additionalProperties":false}),
            strict: true,
            eager_input_streaming: false,
            grammar: None,
        }],
        messages: vec![Message::User {
            content: vec![ContentBlock::Text("Use the ping tool now.".into())],
        }],
        cache_breakpoints: Vec::new(),
        effort: None,
        max_tokens: 128,
        prompt_cache_key: None,
        previous_response_id: None,
    };

    let mut events = provider.stream(request);
    let mut saw_tool_start = false;
    let mut saw_tool_end = false;
    let mut event_count = 0;
    while let Some(event) = events.next().await {
        match event {
            Ok(event) => {
                saw_tool_start |= matches!(event, mc_llm::Event::ToolCallStart { .. });
                saw_tool_end |= matches!(event, mc_llm::Event::ToolCallEnd { .. });
                event_count += 1;
                println!("{event:?}");
            }
            Err(_) => {
                eprintln!("smoke request failed");
                std::process::exit(1);
            }
        }
    }
    println!("streaming_events={event_count} tool_call_started={saw_tool_start} tool_call_completed={saw_tool_end}");
    if event_count == 0 || !saw_tool_start || !saw_tool_end {
        std::process::exit(2);
    }
}
