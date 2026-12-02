//! Tekla Structures models. A model is a folder; its `.db1` is the database (a closed format).
//! What can be told without Tekla: the model's name (the folder's), the database's size, and
//! the drawings in the model's `drawings` folder, counted by kind.

use super::{Fact, ModelInfo, Surroundings, group};

/// Drawing files by extension: general arrangement, assembly, single part, cast unit,
/// multi-drawing.
const DRAWINGS: &[(&str, &str)] = &[
    ("gd", "drawings_ga"),
    ("ad", "drawings_assembly"),
    ("wd", "drawings_single"),
    ("cud", "drawings_cast_unit"),
    ("md", "drawings_multi"),
];

/// What can be told of a Tekla model from its folder.
pub fn info(_len: u64, around: &Surroundings) -> ModelInfo {
    let mut facts = vec![Fact::key("format", "Tekla Structures")];
    if let Some(name) = &around.folder_name {
        facts.push(Fact::key("tekla_model", name.clone()));
    }
    let mut total = 0u64;
    for (ext, key) in DRAWINGS {
        let n = around
            .drawings
            .iter()
            .filter(|name| {
                name.rsplit_once('.')
                    .is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
            })
            .count() as u64;
        total += n;
        if n > 0 {
            facts.push(Fact::key(key, group(n)));
        }
    }
    if total > 0 {
        facts.insert(2.min(facts.len()), Fact::key("drawings", group(total)));
    }
    ModelInfo {
        picture: None,
        facts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_drawings() {
        let around = Surroundings {
            folder_name: Some("Nha xuong".into()),
            drawings: ["a.gd", "b.ad", "c.ad", "d.wd", "readme.txt"]
                .map(String::from)
                .to_vec(),
        };
        let info = info(1000, &around);
        let values: Vec<_> = info.facts.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(
            values,
            ["Tekla Structures", "Nha xuong", "4", "1", "2", "1"]
        );
    }
}
