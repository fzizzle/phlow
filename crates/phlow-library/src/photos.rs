//! Pictures of the artists: which there are, and whose they are. One is stored
//! like a cover, square already, so its key loads wherever a cover's does.

pub(crate) mod finder;
pub(crate) mod folders;
mod store;
#[doc(hidden)]
pub mod transport;
mod web;

use std::collections::HashMap;
use std::sync::Arc;

#[doc(hidden)]
pub use web::Waits;

use crate::ids::{ArtistId, CoverKey};

/// Who made a picture that came from the web, and where it is explained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoCredit {
    pub author: Arc<str>,
    pub licence: Arc<str>,
    /// Its page, to open.
    pub page: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtistPhoto {
    pub cover: CoverKey,
    /// `None` for a picture from the music folders.
    pub credit: Option<PhotoCredit>,
}

/// How far the search on the web is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhotoSearch {
    /// Nothing is asked for.
    #[default]
    Off,
    Looking { done: u32, of: u32 },
    Done,
    /// There is no way to the web. It is tried again later.
    Unreachable,
}

/// All pictures there are by now. Each message has the whole of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtistPhotos {
    pub photos: HashMap<ArtistId, ArtistPhoto>,
    pub search: PhotoSearch,
}

impl ArtistPhotos {
    pub fn of(&self, artist: ArtistId) -> Option<&ArtistPhoto> {
        self.photos.get(&artist)
    }
}
