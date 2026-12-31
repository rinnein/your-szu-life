use super::{
    client::Client,
    model::{Admission, Authentication, Course, Query, Snapshot},
    now_ms,
    protocol::{Error, Failure, Result},
    Service,
};
use std::sync::atomic::Ordering;
use tauri::Manager;

const LIVE_REFRESH_INTERVAL_MS: i64 = 20_000;
const FULL_CATALOG_REFRESH_INTERVAL_MS: i64 = 30 * 60 * 1000;
fn full_catalog(category: &str) -> bool {
    matches!(category, "TJKC" | "FANKC" | "TYKC")
}
const LIVE_ADMISSION_RETRY_MS: i64 = 10_000;
const LIVE_ADMISSION_PROBE_MS: i64 = 60_000;
const LIVE_PEER_SESSION_INTERVAL_MS: i64 = 15_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveRefresh {
    Admission(i64),
    Catalog,
}

impl LiveRefresh {
    fn interval(self) -> i64 {
        match self {
            Self::Admission(interval) => interval,
            Self::Catalog => LIVE_REFRESH_INTERVAL_MS,
        }
    }
}

fn live_refresh(snapshot: &Snapshot) -> Option<LiveRefresh> {
    if !snapshot.logged_in || snapshot.authentication != Authentication::Authenticated {
        return None;
    }
    Some(match snapshot.admission {
        Admission::Unchecked | Admission::Initializing => {
            LiveRefresh::Admission(LIVE_ADMISSION_RETRY_MS)
        }
        Admission::Ready if !snapshot.closed && !full_catalog(&snapshot.query.category) => {
            LiveRefresh::Catalog
        }
        _ => LiveRefresh::Admission(LIVE_ADMISSION_PROBE_MS),
    })
}

impl Service {
    pub(super) fn schedule_admission_retry(&self) {
        self.next_live
            .fetch_min(now_ms() + LIVE_ADMISSION_RETRY_MS, Ordering::Relaxed);
    }

    pub(super) fn set_live(&self, label: &str, active: bool) {
        let mut views = self.live_views.lock().unwrap();
        if active {
            let wake = views.is_empty() && !views.contains_key(label);
            views.insert(label.to_owned(), now_ms() + 45_000);
            if wake {
                self.next_live.store(0, Ordering::Relaxed);
            }
        } else {
            views.remove(label);
        }
    }

    pub(super) fn tick_live(&self) {
        let now = now_ms();
        {
            let mut views = self.live_views.lock().unwrap();
            views.retain(|label, expires| {
                *expires > now && self.app.get_webview_window(label).is_some()
            });
            if views.is_empty() || now < self.next_live.load(Ordering::Relaxed) {
                return;
            }
        }
        let Ok(_guard) = self.operation.try_lock() else {
            return;
        };
        let state = self.snapshot();
        let Some(refresh) = live_refresh(&state) else {
            self.next_live
                .store(now + LIVE_PEER_SESSION_INTERVAL_MS, Ordering::Relaxed);
            if !state.context.student.is_empty()
                && self
                    .identity()
                    .is_ok_and(|profile| profile.student_id == state.context.student)
                && matches!(
                    self.reuse_peer_session(&state.context.student),
                    Ok(super::peers::PeerReuse::Reused)
                )
                && self.snapshot().can_select()
            {
                let _ = self.resume_authenticated();
            }
            return;
        };
        self.next_live
            .store(now + refresh.interval(), Ordering::Relaxed);
        let result = (|| {
            let profile = self.identity()?;
            if !state.context.student.is_empty() && profile.student_id != state.context.student {
                return Err(Error::new(Failure::Session, "账号已切换"));
            }
            let client = self.client(false)?;
            match refresh {
                LiveRefresh::Catalog => {
                    self.refresh_live(&client, &profile.student_id, state.query, true)
                }
                LiveRefresh::Admission(_) => {
                    self.refresh_context(&client, &profile.student_id)?;
                    if self.snapshot().can_select() {
                        self.resume_authenticated()?;
                    }
                    Ok(())
                }
            }
        })();
        if let Err(error) = result {
            if matches!(
                error.kind,
                Failure::Session | Failure::AdmissionRestricted | Failure::Initializing
            ) {
                let _ = self.record_admission_error(&error);
            }
        }
    }

    pub(super) fn refresh_live(
        &self,
        client: &Client,
        student: &str,
        query: Query,
        automatic: bool,
    ) -> Result<()> {
        let current = self.snapshot();
        let full = full_catalog(&query.category);
        if !automatic
            && current.query.category == query.category
            && current.updated_at.is_some_and(|t| {
                now_ms() - t
                    < if full {
                        FULL_CATALOG_REFRESH_INTERVAL_MS
                    } else {
                        1500
                    }
            })
            && current.refresh_error.is_empty()
        {
            return Ok(());
        }
        self.state.lock().unwrap().refreshing = true;
        self.publish();
        let result: Result<()> = (|| {
            if automatic || !self.has_recent_admission(&current) {
                self.refresh_context(client, student)?;
            }
            self.require_admission()?;
            let state = self.snapshot();
            if automatic && state.closed {
                return Ok(());
            }
            let full = full_catalog(&query.category);
            let stored_query = if full {
                Query {
                    keyword: String::new(),
                    page: 0,
                    category: query.category.clone(),
                }
            } else {
                query.clone()
            };
            let scope = serde_json::to_string(&(&state.context, &stored_query)).unwrap();
            if !automatic && (state.query != stored_query || state.updated_at.is_none()) {
                let cached = self
                    .cache
                    .lock()
                    .unwrap()
                    .get::<(Vec<Course>, bool, i64)>(student, "catalog", &scope)
                    .map_err(Error::from)?;
                if let Some((courses, complete, updated)) = cached {
                    let mut s = self.state.lock().unwrap();
                    s.courses = courses;
                    s.complete = complete;
                    s.updated_at = Some(updated);
                    s.query = stored_query.clone();
                    drop(s);
                    self.publish();
                }
            }
            let full = full_catalog(&query.category);
            let (mut courses, complete) = if full {
                (client.catalog_all(&state.context, &query)?, true)
            } else {
                client.catalog(&state.context, &query)?
            };
            if query.category != "TJKC" {
                self.cache
                    .lock()
                    .unwrap()
                    .mark_recommended(&state.context, &mut courses)
                    .map_err(Error::from)?;
            }
            if self.identity()?.student_id != student {
                return Err(Error::new(Failure::Session, "账号已切换"));
            }
            let now = now_ms();
            self.cache
                .lock()
                .unwrap()
                .put(student, "catalog", &scope, &(&courses, complete, now))
                .map_err(Error::from)?;
            {
                let mut s = self.state.lock().unwrap();
                s.courses = courses;
                s.query = stored_query;
                s.complete = complete;
                s.updated_at = Some(now);
            }
            self.reconcile(client)
        })();
        let mut state = self.state.lock().unwrap();
        state.refreshing = false;
        state.refresh_error = result
            .as_ref()
            .err()
            .map(|err| err.message.clone())
            .unwrap_or_default();
        drop(state);
        if let Some(refresh) = live_refresh(&self.snapshot()) {
            self.next_live
                .store(now_ms() + refresh.interval(), Ordering::Relaxed);
        }
        self.publish();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticated_initialization_probes_before_refetching_a_full_catalog() {
        let initializing = Snapshot {
            logged_in: true,
            authentication: Authentication::Authenticated,
            admission: Admission::Initializing,
            ..Default::default()
        };
        assert_eq!(
            live_refresh(&initializing),
            Some(LiveRefresh::Admission(LIVE_ADMISSION_RETRY_MS))
        );

        let mut ready = Snapshot {
            admission: Admission::Ready,
            ..initializing.clone()
        };
        assert_eq!(
            live_refresh(&ready),
            Some(LiveRefresh::Admission(LIVE_ADMISSION_PROBE_MS))
        );
        ready.query.category = "XGXK".into();
        assert_eq!(live_refresh(&ready), Some(LiveRefresh::Catalog));

        let closed = Snapshot {
            closed: true,
            ..ready
        };
        assert_eq!(
            live_refresh(&closed),
            Some(LiveRefresh::Admission(LIVE_ADMISSION_PROBE_MS))
        );

        let restricted = Snapshot {
            admission: Admission::Restricted,
            ..initializing
        };
        assert_eq!(
            live_refresh(&restricted),
            Some(LiveRefresh::Admission(LIVE_ADMISSION_PROBE_MS))
        );
    }
}
