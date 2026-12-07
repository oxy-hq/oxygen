// Shared message types for agent/chat communication
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

impl Message {
    pub fn new(role: String, content: String) -> Self {
        Self { role, content }
    }

    pub fn user(content: String) -> Self {
        Self {
            role: "user".to_string(),
            content,
        }
    }

    pub fn assistant(content: String) -> Self {
        Self {
            role: "assistant".to_string(),
            content,
        }
    }

    pub fn system(content: String) -> Self {
        Self {
            role: "system".to_string(),
            content,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Message` is stored and sent as `{"role": .., "content": ..}`; the JSON is
    /// pinned so a later change to the struct cannot alter it silently.
    #[test]
    fn message_json_is_role_and_content() {
        let json = serde_json::to_value(Message::assistant("hi".into())).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"role": "assistant", "content": "hi"})
        );
        let back: Message = serde_json::from_str(r#"{"role":"user","content":"q"}"#).unwrap();
        assert_eq!((back.role.as_str(), back.content.as_str()), ("user", "q"));
    }
}
