use wd_capture::Frame;
use wd_protocol::VideoProfile;
pub enum Backend {
    Nvenc,
    Amf,
    Qsv,
    VaApi,
    MediaCodec,
    Software,
}
pub struct AccessUnit {
    pub sequence: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}
pub trait VideoCodec {
    type Surface;
    type Error;
    fn configure(
        &mut self,
        preferred: Backend,
        profile: VideoProfile,
        software_fallback: bool,
    ) -> Result<Backend, Self::Error>;
    fn encode(&mut self, frame: Frame<Self::Surface>) -> Result<AccessUnit, Self::Error>;
    fn decode(&mut self, unit: AccessUnit) -> Result<Self::Surface, Self::Error>;
}
