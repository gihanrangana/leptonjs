//! Messages between Node and the host process that owns the window loop.
//!
//! One JSON object per line. Mirrors `packages/native/src/protocol.ts`.

use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowOptions {
    pub visible: bool,
    pub decorations: bool,
    pub center: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub background_color: Option<[u8; 4]>,
    pub dev_tools: Option<bool>,
}

/// Sent by Node to the host.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostCommand {
    Create {
        id: u32,
        url: String,
        title: String,
        init_script: Option<String>,
        options: WindowOptions,
    },
    Show {
        id: u32,
    },
    Close {
        id: u32,
    },
    Reload {
        id: u32,
    },
    OpenDevTools {
        id: u32,
    },
    Quit,
}

/// Sent by the host to Node.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostEvent {
    Created { id: u32 },
    Closed { id: u32 },
    Error { id: u32, message: String },
}

pub fn parse_command(line: &str) -> Result<HostCommand, serde_json::Error> {
    serde_json::from_str(line)
}

/// Returns the event as one line, including the trailing newline.
pub fn serialize_event(event: &HostEvent) -> Result<String, serde_json::Error> {
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_create_as_node_sends_it() {
        let line = concat!(
            r#"{"type":"create","id":1,"url":"http://127.0.0.1:5000","title":"App","#,
            r#""initScript":null,"options":{"visible":true,"decorations":false,"#,
            r#""center":true,"width":800,"backgroundColor":[15,20,25,255],"devTools":true}}"#,
            "\n",
        );

        let expected = HostCommand::Create {
            id: 1,
            url: "http://127.0.0.1:5000".to_string(),
            title: "App".to_string(),
            init_script: None,
            options: WindowOptions {
                visible: true,
                decorations: false,
                center: true,
                width: Some(800),
                height: None,
                background_color: Some([15, 20, 25, 255]),
                dev_tools: Some(true),
            },
        };

        assert_eq!(parse_command(line).unwrap(), expected);
    }

    #[test]
    fn parses_window_commands() {
        assert_eq!(
            parse_command(r#"{"type":"openDevTools","id":2}"#).unwrap(),
            HostCommand::OpenDevTools { id: 2 },
        );
        assert_eq!(
            parse_command(r#"{"type":"quit"}"#).unwrap(),
            HostCommand::Quit,
        );
        assert!(parse_command(r#"{"type":"resize","id":2}"#).is_err());
    }

    #[test]
    fn serializes_events_as_node_reads_them() {
        assert_eq!(
            serialize_event(&HostEvent::Created { id: 3 }).unwrap(),
            "{\"type\":\"created\",\"id\":3}\n",
        );
        assert_eq!(
            serialize_event(&HostEvent::Error {
                id: 3,
                message: "no webview".to_string(),
            })
            .unwrap(),
            "{\"type\":\"error\",\"id\":3,\"message\":\"no webview\"}\n",
        );
    }
}
