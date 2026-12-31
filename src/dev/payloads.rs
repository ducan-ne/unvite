//! What the server keeps between two requests of the client: a question that is too long for a URL,
//! and the source maps of the updates.

use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use percent_encoding::percent_decode_str;

/// A question waits this long for its request.
const LIFETIME: Duration = Duration::from_secs(10 * 60);
const MAX_QUESTIONS: usize = 1024;
const MAX_MAPS: usize = 256;

/// The client asks for an update with the list of what it has. It posts a long list first, and the
/// URL has a token for it, which works once.
#[derive(Default)]
pub struct Questions(HashMap<String, (String, Instant)>);

impl Questions {
    /// The token for a question, or none if too many wait.
    pub fn add(&mut self, question: String) -> Option<String> {
        self.0.retain(|_, (_, added)| added.elapsed() < LIFETIME);
        if self.0.len() >= MAX_QUESTIONS {
            return None;
        }
        let token = super::random_token();
        self.0.insert(token.clone(), (question, Instant::now()));
        Some(token)
    }

    /// The question of a request: the one that its token stands for, or its own query.
    pub fn resolve(&mut self, query: &str) -> Option<String> {
        let token = query.split('&').find_map(|part| part.strip_prefix("t="));
        let Some(token) = token else {
            return Some(query.to_string());
        };
        let token = percent_decode_str(token).decode_utf8().ok()?;
        let (question, added) = self.0.remove(&*token)?;
        (added.elapsed() < LIFETIME).then_some(question)
    }
}

/// The maps of the last updates or lazy chunks. The browser asks for one when its tools are open.
#[derive(Default)]
pub struct Maps {
    maps: VecDeque<(usize, String)>,
    next: usize,
}

impl Maps {
    pub fn add(&mut self, map: String) -> usize {
        // Two tabs with the same code have one map.
        if let Some((id, _)) = self.maps.iter().find(|(_, known)| *known == map) {
            return *id;
        }
        let id = self.next;
        self.next += 1;
        self.maps.push_back((id, map));
        if self.maps.len() > MAX_MAPS {
            self.maps.pop_front();
        }
        id
    }

    pub fn get(&self, id: usize) -> Option<String> {
        self.maps.iter().find(|(known, _)| *known == id).map(|(_, map)| map.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_works_once() {
        let mut questions = Questions::default();
        let token = questions.add("s=1&g=2".into()).expect("a token");
        assert_eq!(questions.resolve(&format!("t={token}&n=1")).as_deref(), Some("s=1&g=2"));
        assert_eq!(questions.resolve(&format!("t={token}&n=2")), None);
        assert_eq!(questions.resolve("s=3&n=1").as_deref(), Some("s=3&n=1"));
    }

    #[test]
    fn equal_maps_are_one() {
        let mut maps = Maps::default();
        let first = maps.add("a".into());
        assert_eq!(maps.add("a".into()), first);
        for number in 0..MAX_MAPS {
            maps.add(number.to_string());
        }
        assert_eq!(maps.get(first), None);
        assert_eq!(maps.get(first + 1).as_deref(), Some("0"));
    }
}
