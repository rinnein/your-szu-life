use super::{
    client::Client,
    model::{Authentication, Mode, Snapshot},
    protocol::{Error, Failure, Result},
    school_cookies, session, Service, Store,
};
use reqwest_cookie_store::CookieStoreMutex;
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Manager};

pub(super) const WAITING: &str = "正在等待同账号设备的选课会话，请稍后重试";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchoolSession {
    mode: Mode,
    token: String,
    cookies: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SessionOffer {
    pub running: bool,
    pub logging_in: bool,
    pub session: Option<SchoolSession>,
}

pub struct PeerOffer {
    pub device_id: String,
    pub offer: SessionOffer,
}

pub struct PeerSessions {
    pub device_id: String,
    pub peers: Vec<PeerOffer>,
    pub complete: bool,
}

pub type FetchPeers = Arc<dyn Fn(&str) -> Option<PeerSessions> + Send + Sync>;

pub fn register(app: &AppHandle, fetch: FetchPeers) {
    app.manage(fetch);
}

pub fn local_offer(app: &AppHandle, student: &str) -> Option<SessionOffer> {
    app.try_state::<Store>()?.0.peer_offer(student)
}

pub(super) struct LoginGuard<'a>(&'a AtomicBool);

impl Drop for LoginGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub(super) enum PeerReuse {
    Reused,
    Waiting,
    Absent,
}

fn can_create_login(peers: &PeerSessions, running: bool) -> bool {
    peers.complete
        && !peers.peers.iter().any(|peer| {
            peer.offer.logging_in
                || (peer.offer.running && (!running || peer.device_id < peers.device_id))
        })
}

fn school_jar(mode: Mode, jar: &CookieStoreMutex) -> Result<Arc<CookieStoreMutex>> {
    let filtered = session::jar("")?;
    {
        let mut store = filtered.lock().unwrap();
        for record in school_cookies::records(jar, mode).into_values() {
            if session::VPN_NAMES.contains(&record.key.0.as_str()) {
                continue;
            }
            let url = record
                .url
                .parse()
                .map_err(|_| Error::new(Failure::Protocol, "选课会话范围无效"))?;
            store
                .parse(&record.header, &url)
                .map_err(|_| Error::new(Failure::Protocol, "选课会话范围无效"))?;
        }
    }
    Ok(filtered)
}

impl SchoolSession {
    fn from_school(mode: Mode, token: String, jar: &CookieStoreMutex) -> Result<Self> {
        let jar = school_jar(mode, jar)?;
        Ok(Self {
            mode,
            token,
            cookies: session::serialize(&jar)?,
        })
    }
}

impl Service {
    fn saved_peer_offer(&self, student: &str, preferred: Mode) -> Option<SchoolSession> {
        let raw = self.credentials.load_academic_sessions().ok().flatten()?;
        let secrets: session::Secrets = serde_json::from_str(&raw).ok()?;
        if secrets.student != student {
            return None;
        }
        let direct = (Mode::Campus, secrets.campus_token, secrets.campus);
        let webvpn = (Mode::Webvpn, secrets.webvpn_token, secrets.webvpn);
        let choices = if preferred == Mode::Webvpn {
            [webvpn, direct]
        } else {
            [direct, webvpn]
        };
        choices.into_iter().find_map(|(mode, token, raw)| {
            if token.is_empty() {
                return None;
            }
            let jar = session::jar(&raw).ok()?;
            SchoolSession::from_school(mode, token, &jar).ok()
        })
    }

    fn peer_offer(&self, student: &str) -> Option<SessionOffer> {
        let profile = self.credentials.load_profile().ok().flatten()?;
        if profile.student_id != student {
            return None;
        }
        let state = self.snapshot();
        let current = state.context.student == student;
        let running = current && (state.running || self.resume_after_auth.is_for(student));
        let logging_in = current && self.creating_session.load(Ordering::Acquire);
        let session = if !current || state.authentication == Authentication::Unknown {
            let preferred = if current {
                state.mode
            } else {
                self.cache_snapshot()
                    .ok()
                    .filter(|snapshot| snapshot.context.student == student)
                    .map_or(state.mode, |snapshot| snapshot.mode)
            };
            self.saved_peer_offer(student, preferred)
        } else if state.authentication == Authentication::Authenticated {
            let active = self
                .shared_sessions
                .lock()
                .unwrap()
                .get(&state.mode)
                .cloned();
            active.and_then(|active| {
                let client = active.client;
                if active.logged_out || client.student != student || client.token.is_empty() {
                    return None;
                }
                SchoolSession::from_school(client.mode, client.token, &client.jar).ok()
            })
        } else {
            None
        };
        if self.credentials.load_profile().ok().flatten()?.student_id != student {
            return None;
        }
        Some(SessionOffer {
            running,
            logging_in,
            session,
        })
    }

    pub(super) fn fetch_peers(&self, student: &str) -> Option<PeerSessions> {
        self.app.try_state::<FetchPeers>()?(student)
    }

    pub(super) fn reuse_peer_session(&self, student: &str) -> Result<PeerReuse> {
        match self.fetch_peers(student) {
            Some(peers) => {
                let outcome = self.adopt_peer_session(student, &peers)?;
                let running = self.snapshot().running || self.resume_after_auth.is_for(student);
                Ok(
                    if matches!(outcome, PeerReuse::Absent) && !can_create_login(&peers, running) {
                        PeerReuse::Waiting
                    } else {
                        outcome
                    },
                )
            }
            None => Ok(PeerReuse::Absent),
        }
    }

    pub(super) fn read_with_peer_session<T>(
        &self,
        student: &str,
        read: impl Fn(&Client) -> Result<T>,
    ) -> Result<T> {
        let attempt = || {
            let client = self.client(false)?;
            let result = read(&client);
            if let Err(error) = &result {
                if matches!(error.kind, Failure::Session | Failure::Needs2fa)
                    && self.snapshot().authentication != Authentication::Expired
                {
                    self.record_admission_error(error)?;
                }
            }
            result
        };
        let failure = match attempt() {
            Err(failure) if matches!(failure.kind, Failure::Session | Failure::Needs2fa) => failure,
            result => return result,
        };
        match self.reuse_peer_session(student)? {
            PeerReuse::Reused => attempt(),
            PeerReuse::Waiting => Err(Error::new(Failure::Session, WAITING)),
            PeerReuse::Absent => Err(failure),
        }
    }

    fn adopt_peer_session(&self, student: &str, peers: &PeerSessions) -> Result<PeerReuse> {
        let state = self.snapshot();
        let mut ordered: Vec<_> = peers.peers.iter().collect();
        ordered.sort_by_key(|peer| (!peer.offer.running, &peer.device_id));
        let mut waiting = !peers.complete;
        let mut checked = Vec::new();
        for peer in ordered {
            let Some(school) = peer.offer.session.as_ref() else {
                continue;
            };
            if checked.contains(&school) {
                continue;
            }
            checked.push(school);
            if school.mode != state.mode && has_unsettled_writes(&state) {
                waiting = true;
                continue;
            }
            let existing = self.shared_client(school.mode)?;
            let source = session::jar(&school.cookies)?;
            let jar = school_jar(school.mode, &source)?;
            if school.mode == Mode::Webvpn {
                let gateway = session::jar(&self.secrets.lock().unwrap().vpn)?;
                session::merge(&jar, &gateway)?;
            }
            let mut candidate =
                Client::from_jar(school.mode, school.token.clone(), jar, student.into())?;
            candidate.generation = existing.generation;
            let info = match candidate.student_info(student) {
                Ok(info) => info,
                Err(error) => {
                    waiting |= !matches!(error.kind, Failure::Session);
                    continue;
                }
            };
            let current = self.snapshot();
            if current.context.student != student
                || current.mode != state.mode
                || self
                    .credentials
                    .load_profile()
                    .map_err(Error::from)?
                    .is_none_or(|p| p.student_id != student)
            {
                return Err(Error::new(Failure::Session, "账号或访问方式已变化，请重试"));
            }
            let same_session = !existing.logged_out
                && existing.client.token == candidate.token
                && school_cookies::records(&existing.client.jar, school.mode)
                    == school_cookies::records(&candidate.jar, school.mode);
            if !same_session {
                self.save_client(&candidate)?;
            }
            {
                let mut state = self.state.lock().unwrap();
                state.mode = school.mode;
                state.authenticated();
            }
            match Client::batch_from_student(student, info) {
                Ok((context, info)) => self.apply_context(&candidate, student, context, info)?,
                Err(error) => self.record_admission_error(&error)?,
            }
            return Ok(PeerReuse::Reused);
        }
        Ok(if waiting {
            PeerReuse::Waiting
        } else {
            PeerReuse::Absent
        })
    }

    pub(super) fn prepare_new_login(&self, student: &str) -> Result<Option<LoginGuard<'_>>> {
        if self.creating_session.swap(true, Ordering::AcqRel) {
            return Err(Error::new(Failure::Session, WAITING));
        }
        let guard = LoginGuard(&self.creating_session);
        if let Some(peers) = self.fetch_peers(student) {
            match self.adopt_peer_session(student, &peers)? {
                PeerReuse::Reused => return Ok(None),
                PeerReuse::Waiting => return Err(Error::new(Failure::Session, WAITING)),
                PeerReuse::Absent => (),
            }
            let running = self.snapshot().running || self.resume_after_auth.is_for(student);
            if !can_create_login(&peers, running) {
                return Err(Error::new(Failure::Session, WAITING));
            }
        }
        Ok(Some(guard))
    }
}

pub(super) fn has_unsettled_writes(state: &Snapshot) -> bool {
    state.plan.pending.is_some() || state.tasks.iter().any(|task| task.pending.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peers(
        local: &str,
        complete: bool,
        remote: &str,
        running: bool,
        logging_in: bool,
    ) -> PeerSessions {
        PeerSessions {
            device_id: local.into(),
            complete,
            peers: vec![PeerOffer {
                device_id: remote.into(),
                offer: SessionOffer {
                    running,
                    logging_in,
                    session: None,
                },
            }],
        }
    }

    #[test]
    fn running_peer_owns_login_with_stable_tiebreak() {
        assert!(!can_create_login(
            &peers("a", true, "b", true, false),
            false
        ));
        assert!(can_create_login(&peers("a", true, "b", true, false), true));
        assert!(!can_create_login(&peers("b", true, "a", true, false), true));
        assert!(can_create_login(
            &peers("b", true, "a", false, false),
            false
        ));
    }

    #[test]
    fn unresolved_plan_and_task_writes_block_mode_takeover() {
        let mut state = Snapshot::default();
        state.plan.pending = Some(super::super::plan::Change {
            course: super::super::model::Course {
                id: "pending".into(),
                ..Default::default()
            },
            drop: false,
        });
        assert!(has_unsettled_writes(&state));

        state.plan.pending = None;
        let task = super::super::model::Task {
            id: "task".into(),
            course: super::super::model::Course::default(),
            old_course: None,
            threshold: 1,
            group: None,
            priority: 0,
            gear: super::super::model::Gear::Medium,
            failures: 0,
            attempts: 0,
            phase: super::super::model::Phase::Selecting,
            message: String::new(),
            next_at: 0,
            started_at: None,
            enabled: true,
            pending: Some(super::super::model::PendingWrite {
                class_id: "class".into(),
                dropping: false,
                phase: super::super::model::Phase::Selecting,
                sent_at: 1,
                accepted: true,
            }),
            one_shot: false,
            goal_observed: false,
        };
        state.tasks.push(task);
        assert!(has_unsettled_writes(&state));

        state.tasks.clear();
        assert!(!has_unsettled_writes(&state));
    }

    #[test]
    fn complete_discovery_without_online_peers_allows_local_login() {
        let sessions = PeerSessions {
            device_id: "local".into(),
            peers: Vec::new(),
            complete: true,
        };
        assert!(can_create_login(&sessions, false));
        assert!(can_create_login(&sessions, true));
    }

    #[test]
    fn incomplete_discovery_or_other_login_prevents_new_login() {
        assert!(!can_create_login(
            &peers("a", false, "b", false, false),
            true
        ));
        assert!(!can_create_login(&peers("a", true, "b", false, true), true));
    }

    #[test]
    fn school_offer_excludes_gateway_and_unrelated_cookies() {
        let jar = session::jar("").unwrap();
        let mode = Mode::Webvpn;
        let url = format!("{}/xsxkapp/", mode.origin()).parse().unwrap();
        {
            let mut store = jar.lock().unwrap();
            store.parse("route=example; Path=/", &url).unwrap();
            store
                .parse(
                    "_webvpn_key=example; Domain=webvpn.szu.edu.cn; Path=/",
                    &url,
                )
                .unwrap();
            let auth = "https://authserver.szu.edu.cn/".parse().unwrap();
            store.parse("CASTGC=example; Path=/", &auth).unwrap();
        }
        let shared = school_jar(mode, &jar).unwrap();
        let names: Vec<_> = shared
            .lock()
            .unwrap()
            .iter_unexpired()
            .map(|cookie| cookie.name().to_owned())
            .collect();
        assert_eq!(names, ["route"]);
    }
}
