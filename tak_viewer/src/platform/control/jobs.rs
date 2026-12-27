//! Keep active jobs addressable even when 256 newer requests arrive.
use super::*;
use std::collections::HashMap;

pub(super) type Jobs = HashMap<String, mpsc::Receiver<Row>>;

#[derive(Debug)]
pub struct Ticket(mpsc::Sender<Row>);

impl Ticket {
    #[cfg(test)]
    pub fn test_pair() -> (Self, mpsc::Receiver<Result<Value, String>>) {
        let (tx, rx) = mpsc::channel();
        (Self(tx), rx)
    }
    pub fn finish(self, result: Result<Value, String>) {
        let _ = self.0.send(result);
    }
}

impl Inbox {
    #[cfg(test)]
    pub(crate) fn isolated_for_static_test() -> Self {
        Self { incoming: mpsc::channel().1, session: Session::new("static-test".into()) }
    }

    #[cfg(test)]
    pub(crate) fn static_test_result(&self, id: &str) -> Option<Row> {
        self.session.collect_jobs();
        self.session.history.borrow().iter().find(|(key, _, _)| key == id).map(|(_, row, _)| row.clone())
    }

    pub fn window(&self) -> &str { &self.session.window }
    pub fn session(&self) -> Session { self.session.clone() }
}

impl Session {
    pub fn start_job(
        &self, id: &str, launch: impl FnOnce(Ticket) -> Result<(), String>,
    ) -> Row {
        let (sender, receiver) = mpsc::channel();
        launch(Ticket(sender))?;
        self.jobs.borrow_mut().insert(id.into(), receiver);
        Ok(serde_json::json!({"job":id,"pending":true}))
    }
}

impl Session {
    pub(super) fn collect_jobs(&self) {
        self.jobs.borrow_mut().retain(|id, rx| {
            let result = match rx.try_recv() {
                Ok(row) => row,
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => Err("작업이 끝나기 전에 중단됐어요.".into()),
            };
            let row = result.map_err(short_error).map(|mut value| {
                value["job"] = Value::String(id.clone());
                value["pending"] = Value::Bool(false);
                value["window"] = Value::String(self.window.clone());
                value["only"] = Value::Bool(true);
                value
            });
            self.history.borrow_mut().retain(|(key, _, _)| key != id);
            self.remember(id, &row);
            false
        });
    }
}
