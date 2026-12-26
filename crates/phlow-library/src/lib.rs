pub mod art;
pub mod db;
mod drive;
pub mod engine;
mod find;
mod folders;
mod group;
pub mod identity;
pub mod ids;
mod original;
pub mod palette;
pub mod photos;
pub mod scan;
pub mod search;
pub mod snapshot;
pub mod synthetic;
pub mod tags;
pub mod text;
pub mod watch;

pub use art::{ArtError, ArtStore, VariantSize, folder_cover};
pub use db::{Db, DbError, SCHEMA_VERSION};
pub use engine::{
    CoverRequest, LibraryCmd, LibraryConfig, LibraryEvent, LibraryHandle, SearchStamp, is_warning, spawn,
    spawn_for_one_run, spawn_waiting, spawn_with_early_import,
};
pub use find::{Found, Mark, What, find, prepare_find};
pub use folders::known_folders;
pub use identity::{
    AlbumKey, album_artist, album_artist_key, album_key, artist_key, display_album, display_title,
    sort_name,
};
pub use ids::{AlbumId, ArtistId, CoverKey, TrackId};
pub use palette::{CoverPalette, pick_palette};
pub use photos::{ArtistPhoto, ArtistPhotos, PhotoCredit, PhotoSearch};
pub use scan::{ScanError, ScanProgress, ScanReport, scan};
pub use search::{SearchHits, matching_album_order, search};
pub use snapshot::{
    AlbumRow, ArtistRow, Column, DEFAULT_SONGS_ORDER, FileStamp, Order, RawAlbum, RawArtist, RawTrack,
    Snapshot, SortKey, TrackRow, choose_opening,
};
pub use synthetic::{synthetic, write_synthetic};
pub use tags::{AudioFormat, TagError, TagRecord, read_front_cover, read_tags};
pub use text::{Bucket, Collator, album_title_key, bucket_of, fold, fold_into, strip_disc_suffix};
