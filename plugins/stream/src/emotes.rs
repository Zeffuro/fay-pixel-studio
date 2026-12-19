mod cache;
mod catalog;
mod decode;
#[cfg(test)]
mod tests;

use std::{sync::Arc, task::Poll, time::Duration};

use cache::{CATALOGS, Cache, IMAGES};
use catalog::{Asset, Catalog, Source};

pub struct Icon {
    pub frames: Vec<(u32, Vec<u8>)>,
}

pub enum Lookup {
    Ready(Arc<Icon>),
    Pending,
    Missing,
}

#[derive(Default)]
pub struct Emotes {
    catalogs: Cache<Source, Catalog, 12>,
    images: Cache<Asset, Icon, 128>,
}

impl Emotes {
    pub fn lookup(
        &mut self,
        channel_numeric_id: &str,
        code: &str,
        twitch_id: Option<&str>,
        third_party: bool,
    ) -> Lookup {
        if let Some(id) = twitch_id {
            return match Asset::twitch(id) {
                Some(asset) => self.image(asset),
                None => Lookup::Missing,
            };
        }
        if !third_party || code.len() > 128 {
            return Lookup::Missing;
        }
        let mut pending = false;
        let mut found = None;
        for source in Source::catalogs(channel_numeric_id) {
            match self.catalogs.get(source, &CATALOGS, Source::load) {
                Poll::Ready(Some(catalog)) if found.is_none() => found = catalog.get(code).cloned(),
                Poll::Pending if found.is_none() => pending = true,
                _ => (),
            }
        }
        match (pending, found) {
            (true, _) => Lookup::Pending,
            (false, Some(asset)) => self.image(asset),
            (false, None) => Lookup::Missing,
        }
    }

    fn image(&mut self, asset: Asset) -> Lookup {
        match self.images.get(asset, &IMAGES, |asset| {
            let bytes = download(request(&asset.url())?, decode::MAX_BYTES)?;
            decode::icon(&bytes)
        }) {
            Poll::Ready(Some(icon)) => Lookup::Ready(icon),
            Poll::Ready(None) => Lookup::Missing,
            Poll::Pending => Lookup::Pending,
        }
    }
}

fn request(url: &str) -> Option<ureq::http::Response<ureq::Body>> {
    crate::network::HTTPS
        .get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(6)))
        .build()
        .call()
        .ok()
}

fn download(mut response: ureq::http::Response<ureq::Body>, limit: u64) -> Option<Vec<u8>> {
    if response.status().as_u16() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .ok()
}
