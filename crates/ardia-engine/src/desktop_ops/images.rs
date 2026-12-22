use base64::Engine as _;

use super::*;
use crate::ImageSource;

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(in crate::desktop) fn fetch_icon_op(
        &self,
        profile: EngineProfileId,
        image: ImageSource<'_>,
        max_bytes: usize,
    ) -> Reply<Option<Vec<u8>>> {
        let mut payload = image.request(max_bytes);
        if let Some((tab, origin)) = image.page {
            let key = match self.shared.state.lock().live_tab(tab) {
                Ok(entry) => entry.key.clone(),
                Err(_) => return Reply::ok(None),
            };
            payload = ImageSource::from(image.url).request(max_bytes);
            payload["key"] = json!(key);
            payload["origin"] = json!(origin);
        }
        let target = self.profile_target(profile, payload);
        let decode = move |answer: Value| {
            if !field::<bool>("fetchIcon", &answer, "bytes")? {
                return Ok(None);
            }
            let data: String = field("fetchIcon", &answer, "data")?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data.as_bytes())
                .map_err(|e| EngineError::BadReply(format!("fetchIcon: {e}")))?;
            if bytes.len() > max_bytes {
                return Err(EngineError::BadReply(format!(
                    "fetchIcon sent {} bytes, over the {max_bytes} asked for",
                    bytes.len()
                )));
            }
            Ok(Some(bytes))
        };
        if self.supports_shared_profile_ops() {
            self.later_on_any_engine("profile.op", target, decode)
        } else {
            self.later("profile.op", target, decode)
        }
    }
}
