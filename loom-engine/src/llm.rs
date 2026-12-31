use std::collections::HashMap;
use std::sync::Arc;
use async_trait::async_trait;
use futures_util::StreamExt;
use rig::agent::{MultiTurnStreamItem, StreamingError};
use rig::message::Message;
use rig::completion::message::AssistantContent;
use rig::streaming::{StreamedAssistantContent, StreamingPrompt};
use rig::{agent::Agent, completion::Document};
use rig::client::ProviderClient;
use rig::completion::PromptError;
use anyhow::{Result, Context};
use tokio::sync::{watch, Mutex};
use crate::config::LlmConfig;
pub use loom_engine_tool_macro::tool;
pub mod tool;
pub mod rig_adapter;
pub use tool::{
    Tool, ToolDefinition, ToolOutput, ToolError,
    FunctionDefinition, format_template
};
pub use rig_adapter::{
    create_rig_agent, create_rig_agent_with_dynamic_tools,
};

/// Number of tools retrieved per request when dynamic tool selection is enabled.
pub const DYNAMIC_TOOL_COUNT: usize = 5;

/// DeepSeek's thinking-mode models require reasoning_content to be replayed on every
/// tool-calling request. rig-core 0.31 does not preserve that correctly, so disable
/// thinking mode for those models while keeping tool calls available.
fn additional_params_for(config: &LlmConfig) -> Option<serde_json::Value> {
    if config.provider == "deepseek"
        && matches!(config.model.as_str(), "deepseek-flash" | "deepseek-v4-pro")
    {
        Some(serde_json::json!({
            "thinking": { "type": "disabled" }
        }))
    } else {
        None
    }
}

/// Incremental events emitted while a narration request is running.
#[derive(Debug, Clone)]
pub enum StreamUpdate {
    /// A new piece of assistant-visible narration text.
    Text(String),
    /// The model requested a tool call.
    ToolCall { name: String },
    /// A tool call finished (successfully or not; the result is sent back to the model).
    ToolResult { name: String },
}

/// Marker error used to distinguish a user-cancelled generation from a real failure.
#[derive(Debug, thiserror::Error)]
#[error("generation cancelled")]
pub struct StreamCancelled;

macro_rules! provider_match {
    (
        $config:expr,
        $dynamic_count:expr,
        $($name:literal => $provider:ident @ $mode:ident),+ $(,)?
    ) => {{
        match $config.provider.as_str() {
            $(
                $name => provider_match!(@inner $config, $dynamic_count, $provider, $mode),
            )+
            _ => anyhow::bail!("Unsupported provider: {}", $config.provider),
        }
    }};

    // 动态工具分支
    (@inner $config:expr, $dynamic_count:expr, $provider:ident, dynamic) => {{
        let client = rig::providers::$provider::Client::from_env();
        let embedding_model = $config.embedding_model.as_ref()
            .ok_or_else(|| anyhow::anyhow!("Provider '{}' requires embedding_model in config for dynamic tools", stringify!($provider)))?;
        let agent = create_rig_agent_with_dynamic_tools(
            client,
            &$config.model,
            embedding_model,
            &$config.system_prompt,
            $dynamic_count,
        ).await
        .with_context(|| format!("Failed to create {} agent with dynamic tools", stringify!($provider)))?;
        let boxed: Box<dyn DynAgent> = Box::new(agent);
        Ok(boxed)
    }};

    // 静态工具分支
    (@inner $config:expr, $dynamic_count:expr, $provider:ident, static) => {{
        let client = rig::providers::$provider::Client::from_env();
        let agent = create_rig_agent(
            client,
            &$config.model,
            &$config.system_prompt,
            additional_params_for($config),
        ).await
        .with_context(|| format!("Failed to create {} agent with static tools", stringify!($provider)))?;
        let boxed: Box<dyn DynAgent> = Box::new(agent);
        Ok(boxed)
    }};
}

pub struct Narrator {
    agent: Mutex<Option<Arc<dyn DynAgent>>>,
    base_system_prompt: Mutex<String>,
}
impl Narrator {
    pub fn new() -> Self {
        Self {
            agent: Mutex::new(None),
            base_system_prompt: Mutex::new(String::new()),
        }
    }
    async fn create_agent_from_config(
        config: &LlmConfig,
        dynamic_tool_count: usize,
    ) -> Result<Box<dyn DynAgent>> {
        // ⬇️ 特殊处理 Anthropic
        if config.provider == "anthropic" {
            // 模仿 OpenAI 的实现
            let base_url: Option<String> = std::env::var("ANTHROPIC_BASE_URL").ok();
            let api_key = std::env::var("ANTHROPIC_API_KEY")
                .context("ANTHROPIC_API_KEY not set in environment")?;
            
            let mut builder = rig::providers::anthropic::Client::builder()
                .api_key(&api_key);
            
            if let Some(base) = base_url {
                builder = builder.base_url(&base);
                tracing::info!("Using custom base_url from env: {}", base);
            }
            
            let client = builder.build()
                .map_err(|e| anyhow::anyhow!("Failed to build Anthropic client: {}", e))?;
            
            let agent = create_rig_agent(
                client,
                &config.model,
                &config.system_prompt,
                additional_params_for(config),
            ).await
            .context("Failed to create Anthropic agent")?;
            
            let boxed: Box<dyn DynAgent> = Box::new(agent);
            return Ok(boxed);
        }

        if config.enable_dynamic {
            provider_match!(config, dynamic_tool_count,
                "azure" => azure @ dynamic,
                "cohere" => cohere @ dynamic,
                "gemini" => gemini @ dynamic,
                "mistral" => mistral @ dynamic,
                "ollama" => ollama @ dynamic,
                "openai" => openai @ dynamic,
                "together" => together @ dynamic,
                "anthropic" => anthropic @ static,
                "deepseek" => deepseek @ static,
                "galadriel" => galadriel @ static,
                "groq" => groq @ static,
                "hyperbolic" => hyperbolic @ static,
                "mira" => mira @ static,
                "moonshot" => moonshot @ static,
                "openrouter" => openrouter @ static,
                "perplexity" => perplexity @ static,
                "xai" => xai @ static,
                "huggingface" => huggingface @ static,
            )
        } else {
            provider_match!(config, dynamic_tool_count,
                "azure" => azure @ static,
                "cohere" => cohere @ static,
                "gemini" => gemini @ static,
                "mistral" => mistral @ static,
                "ollama" => ollama @ static,
                "openai" => openai @ static,
                "together" => together @ static,
                "anthropic" => anthropic @ static,
                "deepseek" => deepseek @ static,
                "galadriel" => galadriel @ static,
                "groq" => groq @ static,
                "hyperbolic" => hyperbolic @ static,
                "mira" => mira @ static,
                "moonshot" => moonshot @ static,
                "openrouter" => openrouter @ static,
                "perplexity" => perplexity @ static,
                "xai" => xai @ static,
                "huggingface" => huggingface @ static,
            )
        }
        
    }
    pub async fn init(
        &self,
        llm_config: &LlmConfig,
        dynamic_tool_count: usize,
    ) -> Result<()> {
        let agent = Self::create_agent_from_config(llm_config, dynamic_tool_count)
            .await
            .context("Failed to initialize agent")?;

        let mut base_guard = self.base_system_prompt.lock().await;
        *base_guard = llm_config.system_prompt.clone();

        let mut guard = self.agent.lock().await;
        if guard.is_some() {
            return Err(anyhow::anyhow!("Narrator already initialized"));
        }
        *guard = Some(Arc::from(agent));

        Ok(())
    }

    pub async fn reload(&self, llm_config: &LlmConfig, dynamic_tool_count: usize) -> Result<()> {
        let agent = Self::create_agent_from_config(llm_config, dynamic_tool_count)
            .await
            .context("Failed to initialize agent")?;

        *self.base_system_prompt.lock().await = llm_config.system_prompt.clone();
        *self.agent.lock().await = Some(Arc::from(agent));
        Ok(())
    }

    /// Stream a narration request.
    ///
    /// `on_update` is invoked for every streamed text delta and for tool lifecycle events,
    /// allowing the caller (the TUI) to repaint incrementally. `cancel` can be notified to
    /// stop generation cooperatively while preserving the context that was already produced.
    pub async fn stream_narrate(
        &self,
        prompt: &str,
        history: &mut Vec<Message>,
        on_update: &mut (dyn FnMut(StreamUpdate) + Send),
        cancel: Option<watch::Receiver<bool>>,
    ) -> Result<String> {
        let guard = self.agent.lock().await;
        let agent = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Narrator not initialized. Call init() first."))?;

        agent.stream_narrate(prompt, history, on_update, cancel).await
    }

    /// Convenience wrapper for callers that don't need incremental updates (e.g. project setup).
    pub async fn stream_narrate_silent(&self, prompt: &str, history: &mut Vec<Message>) -> Result<String> {
        self.stream_narrate(prompt, history, &mut |_| {}, None).await
    }

    pub async fn add_context(&self, doc: &str) -> Result<()> {
        let mut guard = self.agent.lock().await;
        let agent_arc = guard
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Narrator not initialized"))?;

        // 尝试获取 Arc 的唯一可变引用
        let agent = Arc::get_mut(agent_arc)
            .ok_or_else(|| anyhow::anyhow!("Agent is currently shared; cannot mutate. Ensure no other clones exist."))?;

        agent.add_context(doc).await;
        Ok(())
    }

    pub async fn clear_context(&self) -> Result<()> {
        let mut guard = self.agent.lock().await;
        let agent_arc = guard
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Narrator not initialized"))?;

        let agent = Arc::get_mut(agent_arc)
            .ok_or_else(|| anyhow::anyhow!("Agent is currently shared; cannot mutate. Ensure no other clones exist."))?;

        agent.clear_context().await;
        Ok(())
    }

    pub async fn update_preamble(&self, dynamic_rule: Option<&str>) -> Result<()> {
        // 1. 获取缓存的基础提示词
        let base_prompt = self.base_system_prompt.lock().await.clone();
        
        // 2. 智能拼接：如果有动态规则，就追加上去；如果没有，就只用基础提示词
        let full_preamble = match dynamic_rule {
            Some(rule) if !rule.is_empty() => {
                format!(
                    "{}\n\n[CURRENT SESSION DIRECTIVE - HIGHEST PRIORITY]\n{}", 
                    base_prompt, rule
                )
            }
            _ => base_prompt,
        };

        // 3. 获取 Agent 并修改 preamble
        let mut guard = self.agent.lock().await;
        let agent_arc = guard
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Narrator not initialized"))?;

        let agent = Arc::get_mut(agent_arc)
            .ok_or_else(|| anyhow::anyhow!("Agent is currently shared; cannot mutate."))?;

        // 4. 将拼接好的完整提示词设置给 Rig Agent
        agent.set_preamble(full_preamble).await;
        
        Ok(())
    }
}

#[async_trait]
pub trait DynAgent: Send + Sync {
    async fn stream_narrate(
        &self,
        prompt: &str,
        history: &mut Vec<Message>,
        on_update: &mut (dyn FnMut(StreamUpdate) + Send),
        cancel: Option<watch::Receiver<bool>>,
    ) -> Result<String>;
    async fn add_context(&mut self, doc: &str);
    async fn clear_context(&mut self);
    async fn set_preamble(&mut self, preamble: String);
}
#[async_trait]
impl<T> DynAgent for Agent<T>
where
    T: rig::completion::CompletionModel + Send + Sync + 'static,
{
    async fn stream_narrate(
        &self,
        prompt: &str,
        history: &mut Vec<Message>,
        on_update: &mut (dyn FnMut(StreamUpdate) + Send),
        mut cancel: Option<watch::Receiver<bool>>,
    ) -> Result<String> {
        let mut stream = self.stream_prompt(prompt).with_history(history.clone()).await;

        let mut text_buf = String::new();
        let mut tool_names: HashMap<String, String> = HashMap::new();
        let mut final_history: Option<Vec<Message>> = None;
        let mut final_text = String::new();
        let mut stream_error: Option<StreamingError> = None;
        let mut cancelled = false;

        loop {
            let item = if let Some(cancel_rx) = cancel.as_mut() {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            cancelled = true;
                            break;
                        }
                        continue;
                    }
                    item = stream.next() => item,
                }
            } else {
                stream.next().await
            };

            let Some(item) = item else { break };
            match item {
                // 收集纯文本
                Ok(MultiTurnStreamItem::StreamAssistantItem(StreamedAssistantContent::Text(text))) => {
                    let delta = text.text().to_string();
                    text_buf.push_str(&delta);
                    on_update(StreamUpdate::Text(delta));
                }
                Ok(MultiTurnStreamItem::StreamAssistantItem(StreamedAssistantContent::ToolCall { tool_call, .. })) => {
                    let name = tool_call.function.name.clone();
                    tool_names.insert(tool_call.id.clone(), name.clone());
                    // If the model wrote text before a tool call, keep it visually separated from
                    // the narration of the following turn.
                    if !text_buf.is_empty() && !text_buf.ends_with('\n') {
                        text_buf.push_str("\n\n");
                        on_update(StreamUpdate::Text("\n\n".to_string()));
                    }
                    on_update(StreamUpdate::ToolCall { name });
                }
                Ok(MultiTurnStreamItem::StreamUserItem(rig::streaming::StreamedUserContent::ToolResult { tool_result, .. })) => {
                    let name = tool_names.get(&tool_result.id).cloned().unwrap_or_default();
                    on_update(StreamUpdate::ToolResult { name });
                }
                // 捕获正常结束的 FinalResponse
                Ok(MultiTurnStreamItem::FinalResponse(resp)) => {
                    final_text = resp.response().to_string();
                    final_history = resp.history().map(|h| h.to_vec());
                }
                Ok(_) => {} // 忽略 ToolCall delta 等
                Err(e) => {
                    tracing::error!("stream error: {e:?}");
                    stream_error = Some(e);
                    break;
                }
            }
        }

        // A partially received narration is still useful context and is already visible to the
        // player, so remember it if no complete history is available.
        let preserve_partial = |history: &mut Vec<Message>, text: &str| {
            history.push(Message::user(prompt));
            if !text.trim().is_empty() {
                history.push(Message::assistant(text));
            }
        };

        if cancelled {
            preserve_partial(history, &text_buf);
            return Err(StreamCancelled.into());
        }

        if let Some(err) = stream_error {
            match err {
                StreamingError::Prompt(prompt_error) => match *prompt_error {
                    PromptError::MaxTurnsError { max_turns, chat_history, .. } => {
                        *history = *chat_history;
                        anyhow::bail!(
                            "The model did not finish within the configured max_turns ({}). Increase Max Turns or simplify the request.",
                            max_turns
                        );
                    }
                    PromptError::PromptCancelled { chat_history, reason } => {
                        *history = *chat_history;
                        anyhow::bail!("Generation was cancelled by the model/provider: {}", reason);
                    }
                    other => {
                        preserve_partial(history, &text_buf);
                        return Err(anyhow::Error::new(other));
                    }
                },
                other => {
                    preserve_partial(history, &text_buf);
                    return Err(anyhow::Error::new(other));
                }
            }
        }

        if let Some(history_from_stream) = final_history {
            *history = history_from_stream;
            // Rig stores only the final turn's text in history when a turn made tool calls,
            // while the UI streamed everything. Keep the model's memory aligned with what the
            // player actually read so later turns don't contradict it.
            if !text_buf.is_empty() {
                let full_text = text_buf.clone();
                match history.last_mut() {
                    Some(Message::Assistant { content, .. }) => {
                        // Keep non-text blocks (notably DeepSeek's reasoning_content and
                        // provider signatures) intact; only replace/append the visible text.
                        let mut blocks: Vec<AssistantContent> = content
                            .iter()
                            .filter(|item| !matches!(item, AssistantContent::Text(_)))
                            .cloned()
                            .collect();
                        blocks.push(AssistantContent::text(full_text));
                        if let Ok(updated) = rig::OneOrMany::many(blocks) {
                            *content = updated;
                        }
                    }
                    _ => history.push(Message::assistant(full_text)),
                }
            }
        } else {
            preserve_partial(history, &text_buf);
        }

        // Some providers may expose the final text only in FinalResponse.
        if text_buf.is_empty() && !final_text.is_empty() {
            text_buf = final_text;
            on_update(StreamUpdate::Text(text_buf.clone()));
        }

        Ok(text_buf)
    }

    async fn add_context(&mut self, doc: &str) {
        self.static_context.push(Document {
            id: format!("static_doc_{}", self.static_context.len()),
            text: doc.into(),
            additional_props: HashMap::new(),
        });
    }

    async fn clear_context(&mut self) {
        self.static_context.clear();
    }

    async fn set_preamble(&mut self, preamble: String) {
        self.preamble = Some(preamble);
    }
}
