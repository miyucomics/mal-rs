#![warn(clippy::pedantic)]
#![allow(clippy::too_many_lines)]

use std::{cell::RefCell, fs::File, io::Read, rc::Rc};

use crate::{
    env::{Env, EnvRef},
    printer::print_str,
    reader::read_str,
    types::Atom,
};

macro_rules! two_int_op {
    ($op:literal, $f:expr) => {
        Atom::Function(Rc::new(|args| match args {
            [Atom::Int(a), Atom::Int(b)] => Ok($f(*a, *b)),
            _ => Err(format!("improper arguments for '{}'", $op)),
        }))
    };
}

macro_rules! is_type_op {
    ($($ps:pat),*) => {
        |atoms: &[Atom]| Ok(Atom::Bool(atoms.first().is_some_and(|a| matches!(a, $($ps)|*))))
    };
}

fn func(f: fn(&[Atom]) -> Result<Atom, String>) -> Atom {
    Atom::Function(Rc::new(f))
}

fn standard_library() -> Vec<(&'static str, Atom)> {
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
    lib.push(("list?", func(is_type_op!(Atom::List(_)))));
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
    lib.push(("atom?", func(is_type_op!(Atom::Atom(_)))));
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
    lib.push((
        "macro?",
        func(|atoms| {
            Ok(Atom::Bool(matches!(
                atoms.first(),
                Some(Atom::Lambda { is_macro: true, .. })
            )))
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
