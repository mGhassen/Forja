use std::fs;
use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Deserialize)]
pub struct FixtureFile {
    pub movie: Vec<Fixture>,
    pub tv: Vec<Fixture>,
    #[serde(default)]
    pub anime: Vec<Fixture>,
    #[serde(default)]
    pub drama: Vec<Fixture>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fixture {
    #[serde(default)]
    pub tmdb_id: String,
    #[serde(default)]
    pub imdb_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: String,
    #[serde(default)]
    pub season: u32,
    #[serde(default)]
    pub episode: u32,
    #[serde(default)]
    pub mal_id: String,
    #[serde(default)]
    pub anilist_id: String,
    #[serde(default)]
    pub media: String,
}

impl Fixture {
    pub fn to_ctx(&self, config: &Value) -> Value {
        let media = if self.media.is_empty() {
            if self.season > 0 {
                "tv"
            } else {
                "movie"
            }
        } else {
            self.media.as_str()
        };
        let episode = if self.episode == 0 { 1 } else { self.episode };
        let season = if self.season == 0 && media == "tv" {
            1
        } else {
            self.season
        };
        json!({
            "tmdbId": self.tmdb_id,
            "imdbId": self.imdb_id,
            "malId": self.mal_id,
            "anilistId": self.anilist_id,
            "mappedEpisode": episode,
            "type": media,
            "season": season,
            "episode": episode,
            "title": self.title,
            "year": self.year,
            "url": "",
            "config": config,
        })
    }

    pub fn id_label(&self) -> String {
        format!(
            "{}:{}:S{}E{}",
            self.media,
            self.tmdb_id,
            self.season.max(1),
            self.episode.max(1)
        )
    }
}

pub fn load_fixtures(path: &Path) -> Result<FixtureFile, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("fixtures {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid fixtures: {e}"))
}

pub fn builtin_fixtures() -> FixtureFile {
    FixtureFile {
        movie: vec![
            Fixture {
                tmdb_id: "550".into(),
                imdb_id: "tt0137523".into(),
                title: "Fight Club".into(),
                year: "1999".into(),
                season: 0,
                episode: 0,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "movie".into(),
            },
            Fixture {
                tmdb_id: "27205".into(),
                imdb_id: "tt1375666".into(),
                title: "Inception".into(),
                year: "2010".into(),
                season: 0,
                episode: 0,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "movie".into(),
            },
            Fixture {
                tmdb_id: "155".into(),
                imdb_id: "tt0468569".into(),
                title: "The Dark Knight".into(),
                year: "2008".into(),
                season: 0,
                episode: 0,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "movie".into(),
            },
            Fixture {
                tmdb_id: "157336".into(),
                imdb_id: "tt0816692".into(),
                title: "Interstellar".into(),
                year: "2014".into(),
                season: 0,
                episode: 0,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "movie".into(),
            },
        ],
        tv: vec![
            Fixture {
                tmdb_id: "1396".into(),
                imdb_id: "tt0903747".into(),
                title: "Breaking Bad".into(),
                year: "2008".into(),
                season: 1,
                episode: 1,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "tv".into(),
            },
            Fixture {
                tmdb_id: "94997".into(),
                imdb_id: "tt11198330".into(),
                title: "House of the Dragon".into(),
                year: "2022".into(),
                season: 1,
                episode: 1,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "tv".into(),
            },
            Fixture {
                tmdb_id: "1399".into(),
                imdb_id: "tt0944947".into(),
                title: "Game of Thrones".into(),
                year: "2011".into(),
                season: 1,
                episode: 1,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "tv".into(),
            },
            Fixture {
                tmdb_id: "66732".into(),
                imdb_id: "tt4574334".into(),
                title: "Stranger Things".into(),
                year: "2016".into(),
                season: 1,
                episode: 1,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "tv".into(),
            },
        ],
        anime: vec![
            Fixture {
                tmdb_id: "1429".into(),
                imdb_id: String::new(),
                title: "Attack on Titan".into(),
                year: "2013".into(),
                season: 1,
                episode: 1,
                mal_id: "16498".into(),
                anilist_id: "16498".into(),
                media: "anime".into(),
            },
            Fixture {
                tmdb_id: "95479".into(),
                imdb_id: String::new(),
                title: "Jujutsu Kaisen".into(),
                year: "2020".into(),
                season: 1,
                episode: 1,
                mal_id: "40748".into(),
                anilist_id: "113415".into(),
                media: "anime".into(),
            },
            Fixture {
                tmdb_id: "37854".into(),
                imdb_id: String::new(),
                title: "One Piece".into(),
                year: "1999".into(),
                season: 1,
                episode: 1,
                mal_id: "21".into(),
                anilist_id: "21".into(),
                media: "anime".into(),
            },
            Fixture {
                tmdb_id: "85937".into(),
                imdb_id: String::new(),
                title: "Demon Slayer".into(),
                year: "2019".into(),
                season: 1,
                episode: 1,
                mal_id: "38000".into(),
                anilist_id: "101922".into(),
                media: "anime".into(),
            },
        ],
        drama: vec![
            Fixture {
                tmdb_id: "93405".into(),
                imdb_id: "tt10919420".into(),
                title: "Squid Game".into(),
                year: "2021".into(),
                season: 1,
                episode: 1,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "tv".into(),
            },
            Fixture {
                tmdb_id: "100757".into(),
                imdb_id: String::new(),
                title: "Crash Landing on You".into(),
                year: "2019".into(),
                season: 1,
                episode: 1,
                mal_id: String::new(),
                anilist_id: String::new(),
                media: "tv".into(),
            },
        ],
    }
}

/// Pick fixture pool for a plugin based on its types.
pub fn fixtures_for_types(file: &FixtureFile, types: &[String]) -> Vec<Fixture> {
    let lower: Vec<String> = types.iter().map(|t| t.to_ascii_lowercase()).collect();
    if lower.iter().any(|t| t == "anime") && !lower.iter().any(|t| t == "movie" || t == "tv") {
        return file.anime.clone();
    }
    if lower.iter().any(|t| t == "drama") && !lower.iter().any(|t| t == "movie" || t == "tv") {
        return file.drama.clone();
    }
    if lower.iter().any(|t| t == "movie") && !lower.iter().any(|t| t == "tv") {
        return file.movie.clone();
    }
    if lower.iter().any(|t| t == "tv") && !lower.iter().any(|t| t == "movie") {
        return file.tv.clone();
    }
    // Mixed movie+tv (common): try TV then movie.
    let mut out = file.tv.clone();
    out.extend(file.movie.clone());
    if lower.iter().any(|t| t == "anime") {
        out.extend(file.anime.clone());
    }
    if lower.iter().any(|t| t == "drama") {
        out.extend(file.drama.clone());
    }
    out
}
