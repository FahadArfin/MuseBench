use super::*;
use rusqlite::{params, Transaction, TransactionBehavior};
use std::time::Instant;

pub(crate) fn unavailable(_: rusqlite::Error) -> StatusCode {
    FAILED
}

impl AppState {
    pub(crate) async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = db.lock().map_err(|_| FAILED)?;
            let tx = guard
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(unavailable)?;
            let v = f(&tx)?;
            tx.commit().map_err(unavailable)?;
            Ok(v)
        })
        .await
        .map_err(|_| FAILED)?
    }
    pub(crate) async fn reserve(&self, h: &HeaderMap, seconds: u32) -> Result<Lease> {
        let token = bearer(h)?;
        let id = random()?;
        let cfg = self.config.clone();
        let (id, token) = self
            .write(move |tx| {
                let t = now();
                let day = t / 86400;
                let owner: String = tx
                    .query_row(
                        "SELECT owner FROM sessions WHERE token=? AND expires>?",
                        params![token, t],
                        |r| r.get(0),
                    )
                    .map_err(|_| DENIED)?;
                let (user, total): (i64, i64) = tx
                    .query_row(
                        "SELECT COALESCE(sum(seconds) FILTER (WHERE owner=?),0),
                        COALESCE(sum(seconds),0) FROM usage WHERE day=?",
                        params![owner, day],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(unavailable)?;
                let active: u32 = tx
                    .query_row(
                        "SELECT count(*) FROM usage WHERE owner=? AND until>?",
                        params![owner, t],
                        |r| r.get(0),
                    )
                    .map_err(unavailable)?;
                if seconds == 0
                    || active >= 2
                    || user + i64::from(seconds) > i64::from(cfg.user_seconds)
                    || total + i64::from(seconds) > i64::from(cfg.total_seconds)
                {
                    return Err(LIMIT);
                }
                tx.execute(
                    "INSERT INTO usage VALUES (?,?,?,?,?)",
                    params![id, owner, day, seconds, t + i64::from(seconds) + 60],
                )
                .map_err(unavailable)?;
                Ok((id, token))
            })
            .await?;
        Ok(Lease {
            state: self.clone(),
            id,
            token,
            seconds,
            start: None,
        })
    }
}

// Keep the maximum reservation on crash. Only a completed lease earns a refund.
pub(crate) struct Lease {
    state: AppState,
    id: String,
    token: String,
    seconds: u32,
    start: Option<Instant>,
}
impl Lease {
    pub(crate) fn stream(&mut self) {
        self.start = Some(Instant::now());
    }
    pub(crate) async fn charge(&mut self, seconds: u32) -> bool {
        if seconds == 0 || seconds > self.seconds || self.start.is_some() {
            return false;
        }
        let id = self.id.clone();
        let ok = self
            .state
            .write(move |tx| {
                tx.execute(
                    "UPDATE usage SET seconds=? WHERE id=?",
                    params![seconds, id],
                )
                .map_err(unavailable)
            })
            .await
            == Ok(1);
        if ok {
            self.seconds = seconds;
        }
        ok
    }
    pub(crate) async fn valid(&self) -> bool {
        let token = self.token.clone();
        self.state
            .write(move |tx| {
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE token=? AND expires>?)",
                    params![token, now()],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(unavailable)
            })
            .await
            .unwrap_or(false)
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let Some(rt) = tokio::runtime::Handle::try_current().ok() else {
            return;
        };
        let used = self
            .start
            .map(|s| (s.elapsed().as_secs() + 2).min(self.seconds as u64) as u32)
            .unwrap_or(self.seconds);
        let state = self.state.clone();
        let id = self.id.clone();
        rt.spawn(async move {
            let _ = state
                .write(move |tx| {
                    tx.execute(
                        "UPDATE usage SET seconds=?,until=0 WHERE id=?",
                        params![used, id],
                    )
                    .map_err(unavailable)
                })
                .await;
        });
    }
}
