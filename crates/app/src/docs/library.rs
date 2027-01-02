//! The Markdown files in `docs/`: what there is, where links go and where words are.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

const FOLDER: &str = "docs";

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Inside `docs/`, such as `hardware/hub.md`.
    pub path: PathBuf,
    /// Its first heading.
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Library {
    pub pages: Vec<Page>,
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Page {
        path: PathBuf,
        /// The heading after `#`, as GitHub writes them.
        heading: Option<String>,
    },
    /// Another file in the project, from its root.
    File(PathBuf),
    Web,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// The page's title, then the nearest heading above the words.
    pub place: String,
    pub excerpt: String,
    /// Where in the page's text the words are.
    pub range: Range<usize>,
}

struct Heading {
    title: String,
    range: Range<usize>,
}

impl Library {
    pub fn read(project: &Path) -> io::Result<Self> {
        let root = project.join(FOLDER);
        let mut files = Vec::new();
        list(&root, &mut files)?;
        // Pages in the top folder first, then each folder in turn.
        files.sort_by_key(|file| (file.components().count(), file.clone()));
        let pages = files.into_iter().map(|file| {
            let text = fs::read_to_string(&file)?;
            let path = file.strip_prefix(&root).expect("listed from the root");
            let first = headings(&text).into_iter().next();
            Ok(Page {
                title: first.map_or_else(|| path.display().to_string(), |it| it.title),
                path: path.into(),
                text,
            })
        });
        Ok(Self {
            pages: pages.collect::<io::Result<_>>()?,
        })
    }

    pub fn page(&self, path: &Path) -> Option<&Page> {
        self.pages.iter().find(|page| page.path == path)
    }

    /// Where a link written in `from` leads, whether or not anything is there.
    pub fn resolve(&self, from: &Path, url: &str) -> Target {
        if url.contains("://") || url.starts_with("mailto:") {
            return Target::Web;
        }
        let (file, heading) = match url.split_once('#') {
            Some((file, heading)) => (file, Some(heading.to_owned())),
            None => (url, None),
        };
        let path = if file.is_empty() {
            from.into()
        } else {
            let folder = Path::new(FOLDER).join(from);
            let target = tidy(&folder.parent().unwrap_or(Path::new("")).join(file));
            match target.strip_prefix(FOLDER) {
                Ok(page) if self.page(page).is_some() => page.into(),
                _ => return Target::File(target),
            }
        };
        Target::Page { path, heading }
    }

    /// Paragraphs, rows and headings that hold every word, headings first.
    pub fn search(&self, words: &str) -> Vec<Hit> {
        let words: Vec<String> = words
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(bool, Hit)> = Vec::new();
        for page in &self.pages {
            let headings = headings(&page.text);
            for block in blocks(&page.text) {
                let text = page.text[block.clone()].to_ascii_lowercase();
                let found: Option<Vec<usize>> = words.iter().map(|word| text.find(word)).collect();
                let Some(at) = found.and_then(|found| found.into_iter().min()) else {
                    continue;
                };
                let first = words.iter().find(|word| text[at..].starts_with(*word));
                let length = first.map_or(0, String::len);
                let above = headings
                    .iter()
                    .rev()
                    .find(|it| it.range.start <= block.start);
                let heading = above.map_or(&page.title, |heading| &heading.title);
                let place = if *heading == page.title {
                    page.title.clone()
                } else {
                    format!("{} · {heading}", page.title)
                };
                let is_heading = above.is_some_and(|heading| heading.range.start == block.start);
                hits.push((
                    !is_heading,
                    Hit {
                        path: page.path.clone(),
                        place,
                        excerpt: excerpt(&page.text[block.clone()], at),
                        range: block.start + at..block.start + at + length,
                    },
                ));
            }
        }
        hits.sort_by_key(|(after, _)| *after);
        hits.into_iter().map(|(_, hit)| hit).collect()
    }
}

/// The place in `text` that a link's `#heading` means.
pub fn find_heading(text: &str, wanted: &str) -> Option<Range<usize>> {
    headings(text)
        .into_iter()
        .find(|heading| slug(&heading.title) == wanted)
        .map(|heading| heading.range)
}

fn list(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            list(&path, files)?;
        } else if path.extension().is_some_and(|it| it == "md") {
            files.push(path);
        }
    }
    Ok(())
}

/// Works out `..` by name, so it cannot be led elsewhere by links on disk.
fn tidy(path: &Path) -> PathBuf {
    let mut tidied = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                tidied.pop();
            }
            Component::Normal(name) => tidied.push(name),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    tidied
}

/// Each line with where it starts, and whether it is inside a code block.
fn lines(text: &str) -> impl Iterator<Item = (Range<usize>, &str, bool)> {
    let (mut start, mut code) = (0, false);
    text.split_inclusive('\n').map(move |line| {
        let range = start..start + line.trim_end().len();
        start += line.len();
        let fence = line.trim_start().starts_with("```");
        let inside = code || fence;
        code ^= fence;
        (range, line.trim_end(), inside)
    })
}

fn headings(text: &str) -> Vec<Heading> {
    lines(text)
        .filter(|(_, _, code)| !code)
        .filter_map(|(range, line, _)| {
            let title = line.trim_start_matches('#');
            let level = line.len() - title.len();
            ((1..=6).contains(&level) && title.starts_with(' ')).then(|| Heading {
                title: title.trim().into(),
                range: range.start + level + 1..range.end,
            })
        })
        .collect()
}

/// Paragraphs, and single lines where each line stands alone.
fn blocks(text: &str) -> Vec<Range<usize>> {
    let mut blocks: Vec<Range<usize>> = Vec::new();
    let mut continues = false;
    for (range, line, code) in lines(text) {
        let start = line.trim_start();
        let alone = code || start.starts_with(['#', '|', '-', '>']);
        if start.is_empty() {
            continues = false;
            continue;
        }
        match blocks.last_mut() {
            Some(block) if continues && !alone => block.end = range.end,
            _ => {
                let marks = line.len() - line.trim_start_matches(['#', ' ', '-', '|', '>']).len();
                blocks.push(range.start + marks..range.end);
            }
        }
        // A list item runs on to the next line. A heading or a row does not.
        continues = !code && !start.starts_with(['#', '|']);
    }
    blocks
}

/// As GitHub turns a heading into the end of a link.
fn slug(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|letter| letter.is_alphanumeric() || matches!(letter, ' ' | '-' | '_'))
        .map(|letter| if letter == ' ' { '-' } else { letter })
        .collect()
}

/// A line's worth of text around the match.
fn excerpt(block: &str, at: usize) -> String {
    const BEFORE: usize = 40;
    const LENGTH: usize = 140;
    let start = match at.checked_sub(BEFORE) {
        None | Some(0) => 0,
        Some(near) => {
            let mut gaps = block.match_indices(char::is_whitespace);
            gaps.find(|(index, _)| *index >= near)
                .map_or(at, |(index, _)| index.min(at))
        }
    };
    let shown: String = block[start..].chars().take(LENGTH).collect();
    let words: Vec<&str> = shown.split_whitespace().collect();
    let dots = if start > 0 { "…" } else { "" };
    format!("{dots}{}", words.join(" ").replace(['`', '*', '|'], ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Library {
        let page = |path: &str, text: &str| Page {
            path: path.into(),
            title: headings(text)[0].title.clone(),
            text: text.into(),
        };
        Library {
            pages: vec![
                page(
                    "car.md",
                    "# The car\n\nThe lights are wired\nstraight to the unit.\n\n```sh\n# not a heading\n```\n\n## DSC off, and on\n\nHold the button.\n",
                ),
                page(
                    "hardware/hub.md",
                    "# Hub\n\n| K-CAN | 12 MHz |\n| F-CAN | 16 MHz |\n",
                ),
            ],
        }
    }

    #[test]
    fn links_lead_where_github_says() {
        let library = library();
        let page = |path: &str, heading: Option<&str>| Target::Page {
            path: path.into(),
            heading: heading.map(Into::into),
        };
        let from_hub = |url| library.resolve(Path::new("hardware/hub.md"), url);
        assert_eq!(from_hub("../car.md"), page("car.md", None));
        assert_eq!(
            from_hub("../car.md#dsc-off-and-on"),
            page("car.md", Some("dsc-off-and-on"))
        );
        assert_eq!(from_hub("#top"), page("hardware/hub.md", Some("top")));
        assert_eq!(
            from_hub("../../car/units.toml"),
            Target::File("car/units.toml".into())
        );
        assert_eq!(
            from_hub("../../../../etc/passwd"),
            Target::File("etc/passwd".into())
        );
        assert_eq!(from_hub("https://example.com/a.md"), Target::Web);

        let text = &library.pages[0].text;
        let heading = find_heading(text, "dsc-off-and-on").unwrap();
        assert_eq!(&text[heading], "DSC off, and on");
        assert!(find_heading(text, "not-a-heading").is_none());
    }

    #[test]
    fn words_are_found_across_lines_but_not_across_rows() {
        let library = library();
        let hits = library.search("WIRED unit");
        assert_eq!(hits.len(), 1);
        assert_eq!(
            hits[0].excerpt,
            "The lights are wired straight to the unit."
        );
        assert_eq!(&library.pages[0].text[hits[0].range.clone()], "wired");
        assert!(library.search("k-can 16").is_empty());
        assert!(library.search(" ").is_empty());

        let hits = library.search("button");
        assert_eq!(hits[0].place, "The car · DSC off, and on");
    }

    #[test]
    fn headings_are_found_first() {
        let places: Vec<_> = library()
            .search("hub")
            .into_iter()
            .map(|it| it.place)
            .collect();
        assert_eq!(places, ["Hub"]);
        let hits = library().search("dsc");
        assert_eq!(hits[0].excerpt, "DSC off, and on");
    }

    /// Checks the real pages, so a moved or renamed one cannot leave a dead link behind.
    #[test]
    fn every_link_in_the_docs_leads_somewhere() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let library = Library::read(&project).unwrap();
        assert!(!library.pages.is_empty());
        for page in &library.pages {
            for link in page.text.split("](").skip(1) {
                let url = link.split(')').next().unwrap();
                let exists = match library.resolve(&page.path, url) {
                    Target::Web => true,
                    Target::File(path) => project.join(path).exists(),
                    Target::Page { path, heading } => {
                        let text = &library.page(&path).unwrap().text;
                        heading.is_none_or(|it| find_heading(text, &it).is_some())
                    }
                };
                assert!(exists, "{url} in {}", page.path.display());
            }
        }
    }
}
