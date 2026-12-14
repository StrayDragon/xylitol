use std::sync::Mutex;

use async_trait::async_trait;
use tokio::sync::oneshot;
use xylitol_tui::{ChoiceMode, ChoiceOption, ChoiceQuestion};

use xylitol_plugin_sdk::ask::{AskArgs, AskModeArg, AskQuestionArg, AskUserGateway};
use xylitol_plugin_sdk::error::XyToolError;

pub struct PendingAsk {
    pub questions: Vec<AskQuestionArg>,
    pub reply: oneshot::Sender<Result<String, XyToolError>>,
}

pub struct AskHostGateway {
    pending: Mutex<Option<PendingAsk>>,
    pending_remote: Mutex<Option<PendingAsk>>,
    notices: Mutex<Vec<String>>,
    host: Mutex<Option<std::sync::Arc<dyn crate::host_client::HostClient>>>,
}

impl AskHostGateway {
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(None),
            pending_remote: Mutex::new(None),
            notices: Mutex::new(Vec::new()),
            host: Mutex::new(None),
        }
    }

    pub fn set_host_client(&self, client: std::sync::Arc<dyn crate::host_client::HostClient>) {
        if let Ok(mut slot) = self.host.lock() {
            *slot = Some(client);
        }
    }

    pub fn take_pending(&self) -> Option<PendingAsk> {
        let current = self.pending.lock().ok()?.take();
        if current.is_some() {
            return current;
        }
        self.pending_remote.lock().ok()?.take()
    }

    pub fn take_notices(&self) -> Vec<String> {
        self.notices
            .lock()
            .map(|mut notices| std::mem::take(&mut *notices))
            .unwrap_or_default()
    }

    fn push_notice(&self, text: impl Into<String>) {
        if let Ok(mut notices) = self.notices.lock() {
            notices.push(text.into());
        }
    }

    fn spawn_responder(
        &self,
        host: Option<std::sync::Arc<dyn crate::host_client::HostClient>>,
        call_id: String,
        rx: oneshot::Receiver<Result<String, XyToolError>>,
    ) {
        tokio::spawn(async move {
            let answered = rx.await;
            let Some(host) = host else {
                return;
            };
            let payload = answer_payload(answered);
            let _ = host.respond(&call_id, payload).await;
        });
    }

    pub fn push_from_server(&self, call_id: String, method: &str, payload: serde_json::Value) {
        let questions = payload
            .get("questions")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let (tx, rx) = oneshot::channel();
        let host = self.host.lock().ok().and_then(|g| g.clone());
        {
            let Ok(mut slot) = self.pending.lock() else {
                return;
            };
            if slot.is_none() {
                *slot = Some(PendingAsk {
                    questions,
                    reply: tx,
                });
                drop(slot);
                self.spawn_responder(host, call_id, rx);
                return;
            }
        }
        {
            let Ok(mut remote) = self.pending_remote.lock() else {
                return;
            };
            if remote.is_none() {
                *remote = Some(PendingAsk {
                    questions,
                    reply: tx,
                });
                drop(remote);
                self.spawn_responder(host, call_id, rx);
                return;
            }
        }
        log::warn!(
            target: "xylitol::tui",
            "ask slot busy; rejected remote request call_id={call_id} method={method}"
        );
        self.push_notice("ask slot busy — remote request rejected");
        if let Some(host) = host {
            let payload = rejection_payload();
            tokio::spawn(async move {
                let _ = host.respond(&call_id, payload).await;
            });
        }
    }
}

fn rejection_payload() -> serde_json::Value {
    serde_json::json!({ "answer": "" })
}

fn answer_payload(
    answered: Result<Result<String, XyToolError>, oneshot::error::RecvError>,
) -> serde_json::Value {
    match answered {
        Ok(Ok(text)) => serde_json::json!({ "answer": text }),
        Ok(Err(_)) | Err(_) => rejection_payload(),
    }
}

impl Default for AskHostGateway {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AskUserGateway for AskHostGateway {
    async fn prompt(&self, args: AskArgs) -> Result<String, XyToolError> {
        let (tx, rx) = oneshot::channel();
        {
            let mut slot = self.pending.lock().map_err(|_| {
                XyToolError::ExecutionFailed(anyhow::anyhow!("ask gateway poisoned"))
            })?;
            if slot.is_some() {
                return Err(XyToolError::ExecutionFailed(anyhow::anyhow!(
                    "ask already waiting for user"
                )));
            }
            *slot = Some(PendingAsk {
                questions: args.questions,
                reply: tx,
            });
        }
        match rx.await {
            Ok(result) => result,
            Err(_) => Err(XyToolError::Aborted),
        }
    }
}

pub fn ask_questions_to_choice(questions: Vec<AskQuestionArg>) -> Vec<ChoiceQuestion> {
    questions
        .into_iter()
        .map(|q| {
            let label = q
                .label
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| q.id.clone());
            let mode = match q.mode {
                AskModeArg::Single => ChoiceMode::Single,
                AskModeArg::Multi => ChoiceMode::Multi,
            };
            let options = q
                .options
                .into_iter()
                .map(|o| {
                    let mut opt = ChoiceOption::new(o.value, o.label);
                    if let Some(desc) = o.description.filter(|s| !s.is_empty()) {
                        opt = opt.with_description(desc);
                    }
                    if o.recommended {
                        opt = opt.recommended();
                    }
                    opt
                })
                .collect();
            ChoiceQuestion {
                id: q.id,
                label,
                prompt: q.prompt,
                mode,
                options,
                allow_other: q.allow_other,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_rejection_uses_empty_answer() {
        assert_eq!(rejection_payload(), serde_json::json!({"answer": ""}));
    }

    #[test]
    fn ask_answer_carries_choice_result() {
        assert_eq!(
            answer_payload(Ok(Ok(r#"{"status":"answered","answers":[]}"#.into()))),
            serde_json::json!({"answer": "{\"status\":\"answered\",\"answers\":[]}"})
        );
        assert_eq!(
            answer_payload(Ok(Err(XyToolError::Aborted))),
            serde_json::json!({"answer": ""})
        );
    }
}
