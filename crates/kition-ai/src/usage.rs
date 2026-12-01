//! The log of AI calls (`ai_model_usage_logs`): one row per model call, under the purpose that
//! asked for it.

use rusqlite::Connection;
use serde_json::Value;

/// A model call to log.
#[derive(Debug, Clone, Default)]
pub struct NewUsage {
    pub user_id: i64,
    pub provider: String,
    pub model_name: String,
    pub tool: String,
    pub request_type: String,
    pub input_content: String,
    pub output_content: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub status: String,
    pub error_message: String,
    pub response_time_ms: i64,
    pub extra_data: Value,
}

/// Appends a usage log row.
pub fn record(conn: &Connection, usage: &NewUsage) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO ai_model_usage_logs (user_id, ai_model_id, provider, model_name, tool, request_type, \
         input_content, output_content, prompt_tokens, completion_tokens, total_tokens, status, error_message, \
         response_time_ms, extra_data, created_at) VALUES (?1, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        rusqlite::params![
            usage.user_id,
            usage.provider,
            usage.model_name,
            usage.tool,
            usage.request_type,
            usage.input_content,
            usage.output_content,
            usage.prompt_tokens,
            usage.completion_tokens,
            usage.total_tokens,
            if usage.status.is_empty() { "success" } else { usage.status.as_str() },
            usage.error_message,
            usage.response_time_ms,
            usage.extra_data.to_string(),
            kition_core::now_millis(),
        ],
    )?;
    Ok(())
}
