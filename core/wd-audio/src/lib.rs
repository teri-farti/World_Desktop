use wd_protocol::{AudioProfile, SessionId, WorkspaceId};
pub enum Backend {
    WasapiLoopback,
    WasapiRouting,
    PipeWireVirtualSink,
    AAudio,
    Oboe,
}
pub enum Source {
    System,
    Application(u32),
    Seat(WorkspaceId),
    Microphone,
}
pub trait AudioMixer {
    type Error;
    fn route(
        &mut self,
        id: SessionId,
        source: Source,
        backend: Backend,
        profile: AudioProfile,
    ) -> Result<(), Self::Error>;
    fn push_to_talk(&mut self, id: SessionId, pressed: bool);
    fn mix_opus(&mut self, id: SessionId) -> Result<Vec<u8>, Self::Error>;
    fn disconnect(&mut self, id: SessionId);
}
