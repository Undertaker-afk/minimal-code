use std::collections::BTreeMap;

use futures_util::StreamExt;
use mc_llm::{ContentBlock, Event, Message, OpenAiCompatibleProvider, Provider, Request, Tool, ToolResultBlock};
use serde_json::{Value, json};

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
    let tool = Tool {
        name: "ping".into(),
        description: "Return a short acknowledgement.".into(),
        schema: json!({"type":"object","properties":{"message":{"type":"string"}},"required":["message"],"additionalProperties":false}),
        strict: true,
        eager_input_streaming: false,
        grammar: None,
    };
    let first_request = Request {
        model: model.clone(),
        system: vec![ContentBlock::Text(
            "Call the ping tool exactly once with message set to hello.".into(),
        )],
        tools: vec![tool.clone()],
        messages: vec![Message::User {
            content: vec![ContentBlock::Text("Use the ping tool now.".into())],
        }],
        cache_breakpoints: Vec::new(),
        effort: None,
        max_tokens: 128,
        prompt_cache_key: None,
        previous_response_id: None,
    };

    let (first_events, calls) = match collect(&provider, first_request).await {
        Ok(result) => result,
        Err(()) => {
            eprintln!("first smoke request failed");
            std::process::exit(1);
        }
    };
    let Some((id, name, input)) = calls.into_iter().next() else {
        eprintln!("first smoke request returned no tool call");
        std::process::exit(2);
    };
    if name != "ping" {
        eprintln!("first smoke request returned an unexpected tool call");
        std::process::exit(2);
    }

    let second_request = Request {
        model,
        system: vec![ContentBlock::Text(
            "After the tool reply, answer with a short confirmation.".into(),
        )],
        tools: vec![tool],
        messages: vec![
            Message::User {
                content: vec![ContentBlock::Text("Use the ping tool now.".into())],
            },
            Message::Assistant {
                content: vec![ContentBlock::ToolUse {
                    id: id.clone(),
                    name,
                    input,
                }],
            },
            Message::ToolResults {
                results: vec![ToolResultBlock {
                    tool_call_id: id,
                    content: "pong: hello".into(),
                    is_error: false,
                }],
                content: vec![],
            },
            Message::User {
                content: vec![ContentBlock::Text("Confirm the tool reply.".into())],
            },
        ],
        cache_breakpoints: Vec::new(),
        effort: None,
        max_tokens: 128,
        prompt_cache_key: None,
        previous_response_id: None,
    };
    match collect(&provider, second_request).await {
        Ok((second_events, _)) => {
            println!(
                "first_turn_events={} second_turn_accepted=true second_turn_events={}",
                first_events, second_events
            );
        }
        Err(()) => {
            eprintln!("second smoke request failed; tool history was not accepted");
            std::process::exit(3);
        }
    }
}

async fn collect(
    provider: &OpenAiCompatibleProvider,
    request: Request,
) -> Result<(usize, Vec<(String, String, Value)>), ()> {
    let mut events = provider.stream(request);
    let mut current_ids = BTreeMap::new();
    let mut calls = Vec::new();
    let mut event_count = 0;
    while let Some(event) = events.next().await {
        match event {
            Ok(Event::ToolCallStart { id, name }) => {
                current_ids.insert(id, name);
                event_count += 1;
            }
            Ok(Event::ToolCallEnd { id, arguments, .. }) => {
                let name = current_ids.remove(&id).unwrap_or_default();
                calls.push((id, name, arguments));
                event_count += 1;
            }
            Ok(_) => event_count += 1,
            Err(_) => return Err(()),
        }
    }
    if event_count == 0 {
        Err(())
    } else {
        Ok((event_count, calls))
    }
}
