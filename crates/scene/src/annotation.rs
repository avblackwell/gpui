//! Annotations: review comments on an item or on the whole file, stored in the file's
//! Designer block the way Qt Design Studio stores them.
//!
//! An annotation's comments are written as one string: the comment count, then each
//! comment's title, author, text and timestamp, joined by ` //;;// `. The item's
//! annotation name is its `customId`. The file's annotation is the root's
//! `globalAnnotation`, with a review status in `globalAnnotationStatus`.

/// One comment of an annotation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comment {
    pub title: String,
    pub author: String,
    pub text: String,
    /// Seconds since the Unix epoch when the comment was last edited.
    pub timestamp: i64,
}

/// An annotation: a name and its comments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Annotation {
    /// A free-form name for the item, Qt Design Studio's custom id. Empty for none.
    pub name: String,
    pub comments: Vec<Comment>,
}

impl Annotation {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.comments.is_empty()
    }
}

/// Where the design in a file stands in review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReviewStatus {
    InProgress,
    InReview,
    Done,
}

impl ReviewStatus {
    pub const ALL: [ReviewStatus; 3] = [
        ReviewStatus::InProgress,
        ReviewStatus::InReview,
        ReviewStatus::Done,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ReviewStatus::InProgress => "In Progress",
            ReviewStatus::InReview => "In Review",
            ReviewStatus::Done => "Done",
        }
    }

    pub(crate) fn code(self) -> i32 {
        match self {
            ReviewStatus::InProgress => 0,
            ReviewStatus::InReview => 1,
            ReviewStatus::Done => 2,
        }
    }

    pub(crate) fn from_code(code: i32) -> Option<ReviewStatus> {
        ReviewStatus::ALL.into_iter().find(|s| s.code() == code)
    }
}

/// The annotation of the whole file and its review status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileAnnotation {
    pub comments: Vec<Comment>,
    pub status: Option<ReviewStatus>,
}

impl FileAnnotation {
    pub fn is_empty(&self) -> bool {
        self.comments.is_empty() && self.status.is_none()
    }
}

const SEP: &str = " //;;// ";

/// The comments as Qt Design Studio's annotation string.
pub(crate) fn comments_to_string(comments: &[Comment]) -> String {
    let mut parts = vec![comments.len().to_string()];
    for c in comments {
        parts.push(c.title.clone());
        parts.push(c.author.clone());
        parts.push(c.text.clone());
        parts.push(c.timestamp.to_string());
    }
    parts.join(SEP)
}

/// Comments from an annotation string; nothing if it is malformed.
pub(crate) fn comments_from_string(text: &str) -> Vec<Comment> {
    let parts: Vec<&str> = text.split(SEP).collect();
    let Some(count) = parts.first().and_then(|n| n.trim().parse::<usize>().ok()) else {
        return Vec::new();
    };
    if count == 0 || parts.len() != 1 + count * 4 {
        return Vec::new();
    }
    parts[1..]
        .chunks(4)
        .map(|c| Comment {
            title: c[0].to_string(),
            author: c[1].to_string(),
            text: c[2].to_string(),
            timestamp: c[3].trim().parse().unwrap_or(0),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_round_trip() {
        let comments = vec![
            Comment {
                title: "Spacing".into(),
                author: "Alex".into(),
                text: "Use 8 px\nbetween rows".into(),
                timestamp: 1_700_000_000,
            },
            Comment::default(),
        ];
        let text = comments_to_string(&comments);
        assert!(text.starts_with("2 //;;// Spacing //;;// Alex"));
        assert_eq!(comments_from_string(&text), comments);
        assert!(comments_from_string("3 //;;// x").is_empty());
    }
}
