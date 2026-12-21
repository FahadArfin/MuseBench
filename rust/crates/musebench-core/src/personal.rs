//! Safe Personal presentation state. There are no cookies, arbitrary URLs,
//! credentials, scripts, file grants or platform capabilities in this model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalService {
    Muse,
    Chat,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalDestination {
    Bot,
    Chat,
    Ideas,
    Goals,
}
impl PersonalDestination {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "bot" => Some(Self::Bot),
            "chat" => Some(Self::Chat),
            "ideas" => Some(Self::Ideas),
            "goals" => Some(Self::Goals),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Bot => "bot",
            Self::Chat => "chat",
            Self::Ideas => "ideas",
            Self::Goals => "goals",
        }
    }
    pub fn target(self) -> &'static str {
        match self {
            Self::Bot => "https://muse.ai/",
            Self::Chat => "https://www.meta.ai/",
            Self::Ideas => "https://muse.ai/ideas",
            Self::Goals => "https://muse.ai/goals",
        }
    }
    pub fn service(self) -> PersonalService {
        match self {
            Self::Chat => PersonalService::Chat,
            _ => PersonalService::Muse,
        }
    }
}

/// Host-produced identity for async updates; never constructed by a remote page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationTicket {
    view_id: String,
    generation: u64,
    epoch: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationStatus {
    Ready,
    Failed,
}

#[derive(Debug)]
pub struct PersonalViewState {
    view_id: String,
    generation: u64,
    navigation_epoch: u64,
    destination: PersonalDestination,
    loading: bool,
    status: Option<NavigationStatus>,
    back: bool,
    forward: bool,
    closed: bool,
}
impl PersonalViewState {
    pub fn new(id: &str, generation: u64, destination: PersonalDestination) -> Option<Self> {
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return None;
        }
        Some(Self {
            view_id: id.into(),
            generation,
            navigation_epoch: 0,
            destination,
            loading: false,
            status: None,
            back: false,
            forward: false,
            closed: false,
        })
    }
    pub fn navigation_started(
        &mut self,
        destination: PersonalDestination,
    ) -> Option<NavigationTicket> {
        if self.closed {
            return None;
        }
        // No wraparound: exhaustion closes the model instead of reusing an epoch.
        let Some(epoch) = self.navigation_epoch.checked_add(1) else {
            self.close();
            return None;
        };
        self.navigation_epoch = epoch;
        self.destination = destination;
        self.loading = true;
        self.status = None;
        self.back = false;
        self.forward = false;
        Some(NavigationTicket {
            view_id: self.view_id.clone(),
            generation: self.generation,
            epoch,
        })
    }
    pub fn navigation_finished(
        &mut self,
        ticket: NavigationTicket,
        status: NavigationStatus,
        back: bool,
        forward: bool,
    ) -> bool {
        if self.closed
            || !self.loading
            || ticket.view_id != self.view_id
            || ticket.generation != self.generation
            || ticket.epoch != self.navigation_epoch
        {
            return false;
        }
        self.loading = false;
        self.status = Some(status);
        self.back = status == NavigationStatus::Ready && back;
        self.forward = status == NavigationStatus::Ready && forward;
        true
    }
    pub fn view_id(&self) -> &str {
        &self.view_id
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn navigation_epoch(&self) -> u64 {
        self.navigation_epoch
    }
    pub fn status(&self) -> Option<NavigationStatus> {
        self.status
    }
    pub fn is_loading(&self) -> bool {
        self.loading
    }
    pub fn can_go_back(&self) -> bool {
        self.back
    }
    pub fn can_go_forward(&self) -> bool {
        self.forward
    }
    pub fn destination(&self) -> PersonalDestination {
        self.destination
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.loading = false;
        self.status = None;
        self.back = false;
        self.forward = false;
    }
}
