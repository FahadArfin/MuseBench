pub(crate) fn native_error(error: musebench_platform::ordinary_profile::SpacesRequestError) -> HostError {
    use musebench_platform::ordinary_profile::SpacesRequestError;
    match error {
        SpacesRequestError::Rejected => HostError::Rejected,
        SpacesRequestError::Stale | SpacesRequestError::GuestConnectivity(_) => HostError::Stale,
        SpacesRequestError::UnknownOutcome => HostError::UnknownOutcome,
    }
}

pub enum SpacesTicket {
    Bridge(Receiver<Result<Value, HostError>>),
    Native(Receiver<Result<Value, musebench_platform::ordinary_profile::SpacesRequestError>>),
}
impl SpacesTicket {
    pub fn poll(&self) -> Option<(Result<Value, HostError>, Option<&'static str>)> {
        match self {
            Self::Bridge(receiver) => match receiver.try_recv() {
                Ok(value) => Some((value, None)),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => Some((Err(HostError::UnknownOutcome), None)),
            },
            Self::Native(receiver) => match receiver.try_recv() {
                Ok(Err(musebench_platform::ordinary_profile::SpacesRequestError::GuestConnectivity(message))) =>
                    Some((Err(HostError::Stale), Some(message))),
                Ok(value) => Some((value.map_err(native_error), None)),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => Some((Err(HostError::UnknownOutcome), None)),
            },
        }
    }
}
