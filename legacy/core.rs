#![warn(clippy::pedantic)]
#![allow(clippy::too_many_lines)]

use std::{
    cell::RefCell, collections::BTreeMap, fs::File, io::Read, rc::Rc, sync::OnceLock, time::Instant,
};

use crate::{
    env::{Env, EnvRef},
    printer::print_str,
    reader::{read_str, unwrap_map_key},
    readline,
    types::{Atom, MapKey},
};

static START: OnceLock<Instant> = OnceLock::new();

fn func(f: fn(&[Atom]) -> Result<Atom, String>) -> Atom {
    Atom::Function(Rc::new(f))
}

fn keyword_key(atom: &Atom) -> Result<MapKey, String> {
    match atom {
        Atom::Keyword(key) => Ok(MapKey::Keyword(key.clone())),
        Atom::Str(key) => Ok(MapKey::Str(key.clone())),
        _ => Err("hash-map keys must be keywords or strings".to_string()),
    }
}

fn insert_pairs(map: &mut BTreeMap<MapKey, Atom>, atoms: &[Atom]) -> Result<(), String> {
    if !atoms.len().is_multiple_of(2) {
        return Err("expected an even number of key/value arguments".to_string());
    }

    for pair in atoms.as_chunks::<2>().0 {
        map.insert(keyword_key(&pair[0])?, pair[1].clone());
    }

    Ok(())
}

macro_rules! two_int_op {
    ($op:literal, $f:expr) => {
        Atom::Function(Rc::new(|args| match args {
            [Atom::Int(a), Atom::Int(b)] => Ok($f(*a, *b)),
            _ => Err(format!("improper arguments for '{}'", $op)),
        }))
    };
}

macro_rules! type_match_op {
    ($($ps:pat),*) => {
        |atoms: &[Atom]| Ok(Atom::Bool(atoms.first().is_some_and(|a| matches!(a, $($ps)|*))))
    };
}

fn standard_library() -> Vec<(&'static str, Atom)> {
    START.get_or_init(Instant::now);

    let mut lib = Vec::new();
    lib.push(("+", two_int_op!("+", |a, b| Atom::Int(a + b))));
    lib.push(("-", two_int_op!("-", |a, b| Atom::Int(a - b))));
    lib.push(("*", two_int_op!("*", |a, b| Atom::Int(a * b))));
    lib.push((
        "/",
        func(|args| match args {
            [Atom::Int(a), Atom::Int(b)] => a
                .checked_div(*b)
                .map(Atom::Int)
                .ok_or_else(|| "division by zero or overflow".to_string()),
            _ => Err("improper arguments for '/'".to_string()),
        }),
    ));

    lib.push(("list", func(|atoms| Ok(Atom::List(Rc::from(atoms))))));
    lib.push((
        "empty?",
        func(|atoms| match atoms.first().ok_or("empty? needs a list")? {
            Atom::List(list) | Atom::Vector(list) => Ok(Atom::Bool(list.is_empty())),
            _ => Err("empty? needs a list".to_string()),
        }),
    ));
    lib.push((
        "count",
        func(
            |atoms| match atoms.first().ok_or("count needs an argument")? {
                Atom::List(list) | Atom::Vector(list) => Ok(Atom::Int(
                    i32::try_from(list.len()).expect("List overflow?"),
                )),
                _ => Ok(Atom::Int(0)), // for some reason, MAL wants us to return 0 even if it's nil
            },
        ),
    ));
    lib.push((
        "=",
        func(|atoms| {
            let first = atoms.first().ok_or("= needs two atoms")?;
            let second = atoms.get(1).ok_or("= needs two atoms")?;
            Ok(Atom::Bool(first == second))
        }),
    ));
    lib.push(("<", two_int_op!("<", |a, b| Atom::Bool(a < b))));
    lib.push(("<=", two_int_op!("<=", |a, b| Atom::Bool(a <= b))));
    lib.push((">", two_int_op!(">", |a, b| Atom::Bool(a > b))));
    lib.push((">=", two_int_op!(">=", |a, b| Atom::Bool(a >= b))));
    lib.push((
        "pr-str",
        func(|atoms| {
            Ok(Atom::Str(Rc::from(
                atoms
                    .iter()
                    .map(|x| print_str(x, true))
                    .collect::<Vec<String>>()
                    .join(" "),
            )))
        }),
    ));
    lib.push((
        "str",
        func(|atoms| {
            Ok(Atom::Str(Rc::from(
                atoms
                    .iter()
                    .map(|x| print_str(x, false))
                    .collect::<String>(),
            )))
        }),
    ));
    lib.push((
        "prn",
        func(|atoms| {
            let output = atoms
                .iter()
                .map(|x| print_str(x, true))
                .collect::<Vec<String>>()
                .join(" ");
            println!("{output}");
            Ok(Atom::Nil)
        }),
    ));
    lib.push((
        "println",
        func(|atoms| {
            let output = atoms
                .iter()
                .map(|x| print_str(x, false))
                .collect::<Vec<String>>()
                .join(" ");
            println!("{output}");
            Ok(Atom::Nil)
        }),
    ));

    lib.push((
        "read-string",
        func(|atoms| {
            if let Some(Atom::Str(str)) = atoms.first() {
                return match read_str(str) {
                    Ok(a) => Ok(a),
                    Err(error) => Ok(Atom::Str(Rc::from(error.to_string()))),
                };
            }

            Err("read-string needs a string".to_string())
        }),
    ));
    lib.push((
        "slurp",
        func(|atoms| {
            if let Some(Atom::Str(path)) = atoms.first() {
                let mut contents = String::new();
                return match File::open(path.to_string())
                    .and_then(|mut f| f.read_to_string(&mut contents))
                {
                    Ok(_) => Ok(Atom::Str(Rc::from(contents))),
                    Err(e) => Err(e.to_string()),
                };
            }

            Err("slurp needs a string".to_string())
        }),
    ));
    lib.push((
        "atom",
        func(|atoms| {
            let captured = atoms.first().ok_or("atom needs a value")?;
            Ok(Atom::Atom(Rc::new(RefCell::new(captured.clone()))))
        }),
    ));
    lib.push((
        "deref",
        func(|atoms| {
            if let Some(Atom::Atom(inner)) = atoms.first() {
                return Ok(inner.borrow().clone());
            }

            Err("deref needs an atom".to_string())
        }),
    ));
    lib.push((
        "reset!",
        func(|atoms| {
            let Some(Atom::Atom(inner)) = atoms.first() else {
                return Err("reset! needs an atom".to_string());
            };
            let value = atoms.get(1).ok_or("reset! needs a value to put inside")?;
            *inner.borrow_mut() = value.clone();
            Ok(value.clone())
        }),
    ));

    lib.push((
        "cons",
        func(|atoms| {
            let mut atoms = atoms.iter();
            let Some(atom) = atoms.next() else {
                return Err("cons needs an atom to prepend".to_string());
            };
            match atoms.next() {
                Some(Atom::List(existing) | Atom::Vector(existing)) => {
                    let mut new = vec![atom.clone()];
                    new.extend(existing.iter().cloned());
                    Ok(Atom::List(Rc::from(new)))
                }
                _ => Err("cons needs a list or vector to prepend to".to_string()),
            }
        }),
    ));
    lib.push((
        "concat",
        func(|atoms| {
            let mut new = vec![];
            for atom in atoms {
                if let Atom::List(list) | Atom::Vector(list) = atom {
                    new.extend(list.iter().cloned());
                    continue;
                }

                return Err("concat can only take lists".to_string());
            }
            Ok(Atom::List(Rc::from(new)))
        }),
    ));

    lib.push((
        "vec",
        func(|atoms| match atoms.first() {
            Some(Atom::List(inner) | Atom::Vector(inner)) => Ok(Atom::Vector(inner.clone())),
            Some(_) | None => Err("vec needs an argument".to_string()),
        }),
    ));

    lib.push((
        "first",
        func(|atoms| {
            Ok(match atoms.first() {
                Some(Atom::List(list) | Atom::Vector(list)) => {
                    list.first().cloned().unwrap_or(Atom::Nil)
                }
                _ => Atom::Nil,
            })
        }),
    ));
    lib.push((
        "rest",
        func(|atoms| {
            Ok(match atoms.first() {
                Some(Atom::List(list) | Atom::Vector(list)) => {
                    Atom::List(list.iter().skip(1).cloned().collect())
                }
                _ => Atom::List(Rc::from([])),
            })
        }),
    ));
    lib.push((
        "nth",
        func(|atoms| {
            let mut atoms = atoms.iter();

            let Some(Atom::List(list) | Atom::Vector(list)) = atoms.next() else {
                return Err("nth needs a list or vector for its first argument".to_string());
            };

            let Some(Atom::Int(index)) = atoms.next() else {
                return Err("nth needs an int for its second argument".to_string());
            };

            list.get(usize::try_from(*index).map_err(|_| "nth index must be non-negative")?)
                .cloned()
                .ok_or_else(|| "nth index was not within bounds".to_string())
        }),
    ));

    lib.push(("atom?", func(type_match_op!(Atom::Atom(_)))));
    lib.push(("nil?", func(type_match_op!(Atom::Nil))));
    lib.push(("true?", func(type_match_op!(Atom::Bool(true)))));
    lib.push(("false?", func(type_match_op!(Atom::Bool(false)))));
    lib.push(("symbol?", func(type_match_op!(Atom::Symbol(_)))));
    lib.push(("keyword?", func(type_match_op!(Atom::Keyword(_)))));
    lib.push(("string?", func(type_match_op!(Atom::Str(_)))));
    lib.push(("number?", func(type_match_op!(Atom::Int(_)))));
    lib.push(("list?", func(type_match_op!(Atom::List(_)))));
    lib.push(("vector?", func(type_match_op!(Atom::Vector(_)))));
    lib.push(("map?", func(type_match_op!(Atom::Map(_)))));

    lib.push((
        "fn?",
        func(type_match_op!(
            Atom::Lambda {
                is_macro: false,
                ..
            } | Atom::Function(..)
        )),
    ));

    lib.push((
        "macro?",
        func(type_match_op!(Atom::Lambda { is_macro: true, .. })),
    ));

    lib.push((
        "sequential?",
        func(type_match_op!(Atom::List(_) | Atom::Vector(_))),
    ));

    lib.push(("vector", func(|atoms| Ok(Atom::Vector(Rc::from(atoms))))));

    lib.push((
        "symbol",
        func(|atoms| match atoms.first() {
            Some(Atom::Str(name) | Atom::Symbol(name)) => Ok(Atom::Symbol(name.clone())),
            _ => Err("symbol needs a string or symbol".to_string()),
        }),
    ));

    lib.push((
        "keyword",
        func(|atoms| match atoms.first() {
            Some(Atom::Str(name) | Atom::Keyword(name)) => Ok(Atom::Keyword(name.clone())),
            _ => Err("keyword needs a string or keyword".to_string()),
        }),
    ));

    lib.push((
        "hash-map",
        func(|atoms| {
            let mut map = BTreeMap::new();
            insert_pairs(&mut map, atoms)?;
            Ok(Atom::Map(Rc::new(map)))
        }),
    ));

    lib.push((
        "assoc",
        func(|atoms| match atoms.split_first() {
            Some((Atom::Map(map), rest)) => {
                let mut new_map = (**map).clone();
                insert_pairs(&mut new_map, rest)?;
                Ok(Atom::Map(Rc::new(new_map)))
            }
            _ => Err("assoc needs a map as its first argument".to_string()),
        }),
    ));

    lib.push((
        "dissoc",
        func(|atoms| match atoms.split_first() {
            Some((Atom::Map(map), keys)) => {
                let mut new_map = (**map).clone();
                for key in keys {
                    new_map.remove(&keyword_key(key)?);
                }
                Ok(Atom::Map(Rc::new(new_map)))
            }
            _ => Err("dissoc needs a map as its first argument".to_string()),
        }),
    ));

    lib.push((
        "get",
        func(|atoms| match atoms {
            [Atom::Nil, _] => Ok(Atom::Nil),
            [Atom::Map(map), key] => Ok(map.get(&keyword_key(key)?).cloned().unwrap_or(Atom::Nil)),
            _ => Err("get needs a map and a key".to_string()),
        }),
    ));

    lib.push((
        "contains?",
        func(|atoms| match atoms {
            [Atom::Map(map), key] => Ok(Atom::Bool(map.contains_key(&keyword_key(key)?))),
            _ => Err("contains? needs a map and a key".to_string()),
        }),
    ));

    lib.push((
        "keys",
        func(|atoms| match atoms.first() {
            Some(Atom::Map(map)) => Ok(Atom::List(Rc::from(
                map.keys().map(unwrap_map_key).collect::<Vec<Atom>>(),
            ))),
            _ => Err("keys needs a map".to_string()),
        }),
    ));

    lib.push((
        "vals",
        func(|atoms| match atoms.first() {
            Some(Atom::Map(map)) => Ok(Atom::List(Rc::from(
                map.values().cloned().collect::<Vec<Atom>>(),
            ))),
            _ => Err("vals needs a map".to_string()),
        }),
    ));

    lib.push((
        "readline",
        func(|atoms| {
            let [Atom::Str(prompt)] = atoms else {
                return Err("readline: expected a single string argument".to_string());
            };

            Ok(match readline::readline(prompt) {
                Some(line) => Atom::Str(Rc::from(line)),
                None => Atom::Nil,
            })
        }),
    ));

    lib.push((
        "time-ms",
        func(
            |_| match i32::try_from(START.get_or_init(Instant::now).elapsed().as_millis()) {
                Ok(time) => Ok(Atom::Int(time)),
                Err(_) => Err("time overflow".to_string()),
            },
        ),
    ));

    lib.push(("meta", func(|_| Err("unimplemented".to_string()))));
    lib.push(("with-meta", func(|_| Err("unimplemented".to_string()))));

    lib.push((
        "conj",
        func(|atoms| match atoms.split_first() {
            Some((Atom::List(items), new)) => {
                let mut result: Vec<Atom> = new.iter().rev().cloned().collect();
                result.extend(items.iter().cloned());
                Ok(Atom::List(Rc::from(result)))
            }
            Some((Atom::Vector(items), new)) => {
                let mut result = items.to_vec();
                result.extend(new.iter().cloned());
                Ok(Atom::Vector(Rc::from(result)))
            }
            _ => Err("conj needs a list or vector as its first argument".to_string()),
        }),
    ));

    lib.push((
        "seq",
        func(|atoms| match atoms.first() {
            Some(Atom::Nil) => Ok(Atom::Nil),
            Some(Atom::Vector(contents) | Atom::List(contents)) => {
                if contents.is_empty() {
                    Ok(Atom::Nil)
                } else {
                    Ok(Atom::List(Rc::clone(contents)))
                }
            }
            Some(Atom::Str(string)) => {
                if string.is_empty() {
                    Ok(Atom::Nil)
                } else {
                    Ok(Atom::List(Rc::from(
                        string
                            .chars()
                            .map(|x| Atom::Str(Rc::from(String::from(x))))
                            .collect::<Vec<Atom>>(),
                    )))
                }
            }
            _ => Err("seq expects either a list, a vector, a string, or nil".to_string()),
        }),
    ));

    lib
}

#[must_use]
pub fn construct_repl_env() -> EnvRef {
    let repl_env: EnvRef = Env::new(None);
    {
        let mut env = repl_env.borrow_mut();
        for (key, value) in standard_library() {
            env.set(key, value);
        }
    }
    repl_env
}
