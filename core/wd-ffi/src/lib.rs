pub mod api;
mod engine;
#[cfg(feature = "bridge")]
mod frb_generated;
#[cfg(not(target_os = "android"))]
mod texture;
/// Plugin owns native textures. Dart receives only Flutter texture identifiers.
pub trait TextureRegistry {
    type Surface;
    fn present(
        &mut self,
        session: wd_protocol::SessionId,
        surface: Self::Surface,
    ) -> Result<i64, String>;
    fn release(&mut self, texture_id: i64);
}

pub trait HostApi {
    type Sessions: wd_session::SessionManager;
    fn sessions(&mut self) -> &mut Self::Sessions;
}
/// The native texture plugin registers a presenter before requesting frames.
pub fn install_renderer(renderer: engine::Render) -> bool {
    engine::RENDER.set(renderer).is_ok()
}
#[cfg(target_os = "android")]
mod android;
