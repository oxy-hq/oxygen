//! The SSE stream the streaming routes answer with.

use axum::response::sse::Event;
use serde::Serialize;
use tokio::sync::mpsc;

/// Each value `receiver` yields as one SSE `message` event of its JSON, or an
/// `error` event when it does not serialize. Copied from `oxy::utils` (since deleted) in
/// domain S7 (DOMAIN-DESIGN §16.3: about 25 pure lines with no identity, so a
/// copy per surface rather than a shared home).
pub(crate) fn create_sse_stream<T: Serialize>(
    mut receiver: mpsc::Receiver<T>,
) -> impl futures::Stream<Item = Result<Event, axum::Error>> {
    async_stream::stream! {
        while let Some(item) = receiver.recv().await {
            match serde_json::to_string(&item) {
                Ok(json_data) => {
                    yield Ok::<_, axum::Error>(
                        Event::default()
                            .event("message")
                            .data(json_data)
                    );
                }
                Err(e) => {
                    tracing::error!("Failed to serialize data: {}", e);
                    let error_event = serde_json::json!({
                        "message": "Error serializing data"
                    });
                    yield Ok::<_, axum::Error>(
                        Event::default()
                            .event("error")
                            .data(error_event.to_string())
                    );
                }
            }
        }
    }
}
