use std::collections::VecDeque;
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
    pending: Mutex<VecDeque<PendingAsk>>,
    notices: Mutex<Vec<String>>,
    host: Mutex<Option<std::sync::Arc<dyn crate::host_client::HostClient>>>,
}

impl AskHostGateway {
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(VecDeque::new()),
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
        self.pending.lock().ok()?.pop_front()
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
        let depth = {
            let Ok(mut queue) = self.pending.lock() else {
                return;
            };
            queue.push_back(PendingAsk {
                questions,
                reply: tx,
            });
            queue.len()
        };
        self.spawn_responder(host, call_id, rx);
        if depth > 1 {
            log::info!(
                target: "xylitol::tui",
                "ask queued method={method} depth={depth}"
            );
            self.push_notice("ask queued — waiting for current question");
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
            let mut queue = self.pending.lock().map_err(|_| {
                XyToolError::ExecutionFailed(anyhow::anyhow!("ask gateway poisoned"))
            })?;
            queue.push_back(PendingAsk {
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

    fn question_payload(id: &str) -> serde_json::Value {
        serde_json::json!({
            "questions": [{
                "id": id,
                "prompt": "pick one",
                "mode": "single",
                "options": []
            }]
        })
    }

    #[tokio::test]
    async fn remote_asks_queue_in_arrival_order() {
        let gw = AskHostGateway::new();
        gw.push_from_server("c1".into(), "ask", question_payload("q1"));
        gw.push_from_server("c2".into(), "ask", question_payload("q2"));
        gw.push_from_server("c3".into(), "ask", question_payload("q3"));

        let notices = gw.take_notices();
        assert_eq!(
            notices.len(),
            2,
            "each request beyond the first queues with a notice: {notices:?}"
        );
        assert!(
            notices
                .iter()
                .all(|n| n == "ask queued — waiting for current question"),
            "{notices:?}"
        );

        let ids: Vec<String> = std::iter::from_fn(|| gw.take_pending())
            .map(|pending| pending.questions[0].id.clone())
            .collect();
        assert_eq!(ids, vec!["q1", "q2", "q3"], "asks must be FIFO");
        assert!(gw.take_pending().is_none(), "queue must be drained");
    }

    #[tokio::test]
    async fn local_prompt_queues_behind_pending_remote() {
        use std::sync::Arc;
        use xylitol_plugin_sdk::ask::AskArgs;

        let gw = Arc::new(AskHostGateway::new());
        gw.push_from_server("c1".into(), "ask", question_payload("remote"));
        let asking = {
            let gw = gw.clone();
            tokio::spawn(async move {
                let questions = serde_json::from_value(serde_json::json!([{
                    "id": "local",
                    "prompt": "pick one",
                    "mode": "single",
                    "options": []
                }]))
                .expect("local questions");
                gw.prompt(AskArgs { questions }).await
            })
        };
        tokio::task::yield_now().await;

        let first = gw.take_pending().expect("remote ask first");
        assert_eq!(first.questions[0].id, "remote");
        let second = gw.take_pending().expect("local ask queued behind remote");
        assert_eq!(second.questions[0].id, "local");
        assert!(
            gw.take_pending().is_none(),
            "taking one ask MUST leave the rest queued"
        );
        drop(second);
        assert!(
            asking.await.expect("join").is_err(),
            "dropped reply aborts the local ask"
        );
    }
}
