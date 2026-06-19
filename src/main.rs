#![warn(clippy::pedantic)]

mod core;
mod env;
mod printer;
mod reader;
mod readline;
mod types;

use crate::core::construct_repl_env;
use crate::env::Env;
use crate::env::EnvRef;
use crate::printer::print_str;
use crate::reader::read_str;
use crate::readline::readline;
use crate::types::Atom;
use std::{cell::RefCell, collections::BTreeMap, env::args, rc::Rc};

thread_local! {
    static THROWN: RefCell<Option<Atom>> = const { RefCell::new(None) };
}

enum Step {
    Done(Atom),
    Thunk(Atom, EnvRef),
}

fn call_function(func: &Atom, args: &[Atom]) -> Result<Atom, String> {
    match func {
        Atom::Function(f) => f(args),
        Atom::Lambda {
            params,
            body,
            env,
            is_macro: _,
        } => trampoline(eval_step(
            (**body).clone(),
            &Env::new_with_binds(Some(Rc::clone(env)), params, args),
        )),
        _ => Err("expected a function".to_string()),
    }
}

fn trampoline(mut step: Result<Step, String>) -> Result<Atom, String> {
    loop {
        match step? {
            Step::Done(value) => return Ok(value),
            Step::Thunk(input, env) => step = eval_step(input, &env),
        }
    }
}

fn eval_step(input: Atom, env: &EnvRef) -> Result<Step, String> {
    if let Some(debug_val) = Env::get(env, "DEBUG-EVAL") {
        match debug_val {
            Atom::Nil | Atom::Bool(false) => {}
            _ => println!("EVAL: {}", print(&input)),
        }
    }

    match input {
        Atom::Symbol(ref sym) => Env::get(env, sym)
            .map(Step::Done)
            .ok_or(format!("'{sym}' not found")),
        Atom::List(ref atoms) if atoms.is_empty() => Ok(Step::Done(input)),
        Atom::List(ref atoms) => {
            if let Atom::Symbol(sym) = &atoms[0] {
                match sym.as_ref() {
                    "def!" => return special_def(&atoms[1..], env),
                    "let*" => return special_let(&atoms[1..], env),
                    "do" => return special_do(&atoms[1..], env),
                    "if" => return special_if(&atoms[1..], env),
                    "fn*" => return special_fn(&atoms[1..], env),
                    "quote" => return special_quote(&atoms[1..]),
                    "quasiquote" => return special_quasiquote(&atoms[1..], env),
                    "defmacro!" => return special_defmacro(&atoms[1..], env),
                    "try*" => return special_try(&atoms[1..], env),
                    _ => {
                        if let Some(Atom::Lambda {
                            params,
                            body,
                            env: closed_env,
                            is_macro: true,
                        }) = Env::get(env, sym)
                        {
                            let expanded = trampoline(eval_step(
                                *body,
                                &Env::new_with_binds(Some(closed_env), &params, &atoms[1..]),
                            ))?;

                            return Ok(Step::Thunk(expanded, env.clone()));
                        }
                    }
                }
            }

            let head = trampoline(eval_step(atoms[0].clone(), env))?;
            let args = atoms[1..]
                .iter()
                .map(|x| trampoline(eval_step(x.clone(), env)))
                .collect::<Result<Vec<_>, _>>()?;

            match head {
                Atom::Function(func) => Ok(Step::Done(func(&args)?)),
                Atom::Lambda {
                    params,
                    body,
                    env: closed_env,
                    is_macro: _,
                } => Ok(Step::Thunk(
                    *body,
                    Env::new_with_binds(Some(Rc::clone(&closed_env)), &params, &args),
                )),
                _ => Err("first element in a list must be a function".to_string()),
            }
        }
        Atom::Vector(ref atoms) => {
            let evaled = atoms
                .iter()
                .map(|x| trampoline(eval_step(x.clone(), env)))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Step::Done(Atom::Vector(Rc::from(evaled))))
        }
        Atom::Map(ref pairs) => {
            let evaled = pairs
                .iter()
                .map(|(k, v)| trampoline(eval_step(v.clone(), env)).map(|val| (k.clone(), val)))
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            Ok(Step::Done(Atom::Map(Rc::from(evaled))))
        }
        _ => Ok(Step::Done(input)),
    }
}

fn special_def(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let key = match atoms.first() {
        Some(Atom::Symbol(s)) => s.clone(),
        _ => return Err("def! requires a symbol as first argument".to_string()),
    };

    let value = trampoline(eval_step(
        atoms
            .get(1)
            .ok_or("def! requires a value as second argument")?
            .clone(),
        env,
    ))?;

    env.borrow_mut().set(&key, value.clone());
    Ok(Step::Done(value))
}

fn special_let(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let bindings = match atoms.first() {
        Some(Atom::List(b) | Atom::Vector(b)) => b.clone(),
        _ => return Err("let* needs a list of bindings".to_string()),
    };

    let body = atoms
        .get(1)
        .ok_or("let* needs a function to execute")?
        .clone();

    let let_env = Env::new(Some(env.clone()));
    let mut iter = bindings.iter();

    loop {
        match (iter.next(), iter.next()) {
            (Some(Atom::Symbol(key)), Some(other)) => {
                let value = trampoline(eval_step(other.clone(), &let_env))?;
                let_env.borrow_mut().set(key, value);
            }
            (None, _) => break,
            _ => {
                return Err("let* binding list must have symbol/value pairings".to_string());
            }
        }
    }

    Ok(Step::Thunk(body, let_env))
}

fn special_do(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let (last, rest) = atoms
        .split_last()
        .ok_or("do needs at least one expression")?;

    for atom in rest {
        trampoline(eval_step(atom.clone(), env))?;
    }

    Ok(Step::Thunk(last.clone(), env.clone()))
}

fn special_if(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let condition = trampoline(eval_step(
        atoms
            .first()
            .cloned()
            .ok_or("if needs a condition as first argument")?,
        env,
    ))?;

    let branch = match condition {
        Atom::Nil | Atom::Bool(false) => atoms.get(2).cloned().unwrap_or(Atom::Nil),
        _ => atoms.get(1).ok_or("if needs a true branch")?.clone(),
    };

    Ok(Step::Thunk(branch, env.clone()))
}

fn special_fn(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let Some(Atom::List(raw_params) | Atom::Vector(raw_params)) = atoms.first() else {
        return Err("fn* requires a parameter list".to_string());
    };

    let params: Rc<[Rc<str>]> = raw_params
        .iter()
        .map(|x| match x {
            Atom::Symbol(s) => Ok(Rc::clone(s)),
            _ => Err("fn* parameters must be symbols".to_string()),
        })
        .collect::<Result<Vec<_>, _>>()?
        .into();

    let body = atoms.get(1).ok_or("fn* requires a body")?.clone();

    Ok(Step::Done(Atom::Lambda {
        params,
        body: Box::new(body),
        env: Rc::clone(env),
        is_macro: false,
    }))
}

fn special_quote(atoms: &[Atom]) -> Result<Step, String> {
    let atom = atoms.first().ok_or("quote needs an argument")?;
    Ok(Step::Done(atom.clone()))
}

fn special_quasiquote(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let ast = atoms.first().ok_or("quasiquote needs an argument")?;
    Ok(Step::Thunk(quasiquote(ast), env.clone()))
}

fn quasiquote(ast: &Atom) -> Atom {
    match ast {
        Atom::List(atoms) => {
            if let [Atom::Symbol(sym), second, ..] = atoms.as_ref()
                && sym.as_ref() == "unquote"
                && atoms.len() == 2
            {
                return second.clone();
            }

            quasiquote_list(atoms)
        }
        Atom::Vector(atoms) => Atom::List(Rc::from(vec![
            Atom::Symbol(Rc::from("vec")),
            quasiquote_list(atoms),
        ])),
        Atom::Map(_) | Atom::Symbol(_) => {
            Atom::List(Rc::from(vec![Atom::Symbol(Rc::from("quote")), ast.clone()]))
        }
        _ => ast.clone(),
    }
}

fn quasiquote_list(atoms: &[Atom]) -> Atom {
    let mut result = Atom::List(Rc::from(vec![]));

    for el in atoms.iter().rev() {
        let is_splice = matches!(el, Atom::List(inner) if matches!(inner.first(), Some(Atom::Symbol(s)) if s.as_ref() == "splice-unquote"));

        // just building up a snowball
        result = if is_splice {
            // the earlier match has proven that this is a list
            let Atom::List(inner) = el else {
                unreachable!()
            };

            Atom::List(Rc::from(vec![
                Atom::Symbol(Rc::from("concat")),
                inner[1].clone(),
                result,
            ]))
        } else {
            Atom::List(Rc::from(vec![
                Atom::Symbol(Rc::from("cons")),
                quasiquote(el),
                result,
            ]))
        }
    }

    result
}

fn special_defmacro(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let key = match atoms.first() {
        Some(Atom::Symbol(s)) => s.clone(),
        _ => return Err("defmacro! requires a symbol as first argument".to_string()),
    };

    let mut value = trampoline(eval_step(
        atoms
            .get(1)
            .ok_or("defmacro! requires a value as second argument")?
            .clone(),
        env,
    ))?;

    if let Atom::Lambda {
        params,
        body,
        env,
        is_macro: _,
    } = value
    {
        value = Atom::Lambda {
            params,
            body,
            env,
            is_macro: true,
        };
    }

    env.borrow_mut().set(&key, value.clone());
    Ok(Step::Done(value))
}

fn special_try(atoms: &[Atom], env: &EnvRef) -> Result<Step, String> {
    let body = atoms
        .first()
        .ok_or("try* needs a form to evaluate")?
        .clone();

    // if there is no catch clause, it is just a plain evaluation
    let Some(handler) = atoms.get(1) else {
        return Ok(Step::Thunk(body, env.clone()));
    };

    let Atom::List(handler) = handler else {
        return Err("try* second argument must be a catch* handler".to_string());
    };

    let [Atom::Symbol(word), Atom::Symbol(error), handler] = handler.as_ref() else {
        return Err("catch* handler must look like (catch* symbol form)".to_string());
    };

    if word.as_ref() != "catch*" {
        return Err("try* second argument must be a catch* clause".to_string());
    }

    match trampoline(eval_step(body, env)) {
        Ok(value) => Ok(Step::Done(value)),
        Err(message) => {
            let exception = THROWN
                .with(|t| t.borrow_mut().take())
                .unwrap_or_else(|| Atom::Str(Rc::from(message.as_str())));

            let catch_env = Env::new(Some(env.clone()));
            catch_env.borrow_mut().set(error, exception);
            Ok(Step::Thunk(handler.clone(), catch_env))
        }
    }
}

fn print(input: &Atom) -> String {
    print_str(input, true)
}

fn rep(input: &str, env: &EnvRef) -> Result<String, String> {
    let result = (|| {
        let parsed = read_str(input).map_err(|e| format!("{e:?}"))?;
        let evaluated = trampoline(eval_step(parsed, env))?;
        Ok(print(&evaluated))
    })();

    // clean the thread_local to prevent spillover
    if result.is_err() {
        THROWN.with(|t| *t.borrow_mut() = None);
    }

    result
}

const PRELUDE: &str = r#"
(def! not (fn* (a) (if a false true)))
(def! load-file (fn* (f) (eval (read-string (str "(do " (slurp f) "\nnil)")))))
(defmacro! cond (fn* (& xs) (if (> (count xs) 0) (list 'if (first xs) (if (> (count xs) 1) (nth xs 1) (throw "odd number of forms to cond")) (cons 'cond (rest (rest xs)))))))
(def! *host-language* "miyu-rust")
"#;

fn main() {
    let repl_env = construct_repl_env();

    let env_reference = repl_env.clone();
    repl_env.borrow_mut().set(
        "eval",
        Atom::Function(Rc::new(move |atoms| {
            let code = atoms.first().ok_or("eval needs something to eval")?.clone();
            trampoline(eval_step(code, &env_reference))
        })),
    );
    repl_env.borrow_mut().set(
        "swap!",
        Atom::Function(Rc::new(move |atoms| {
            let mut atoms = atoms.iter();

            let Some(Atom::Atom(inner)) = atoms.next() else {
                return Err("swap! needs an atom".to_string());
            };

            let swapper = atoms.next().ok_or("swap! needs a function")?.clone();

            let mut args = vec![inner.borrow().clone()];
            args.extend(atoms.cloned());

            let new = call_function(&swapper, &args)?;
            *inner.borrow_mut() = new.clone();
            Ok(new)
        })),
    );
    repl_env.borrow_mut().set(
        "throw",
        Atom::Function(Rc::new(|atoms: &[Atom]| -> Result<Atom, String> {
            let value = atoms.first().cloned().unwrap_or(Atom::Nil);
            let message = print_str(&value, false);
            THROWN.with(|t| *t.borrow_mut() = Some(value));
            Err(message)
        })),
    );
    repl_env.borrow_mut().set(
        "apply",
        Atom::Function(Rc::new(|atoms| -> Result<Atom, String> {
            let [func, middle @ .., last] = atoms else {
                return Err("apply needs a function and a list of arguments".to_string());
            };

            let (Atom::List(tail) | Atom::Vector(tail)) = last else {
                return Err("apply's last argument must be a list or vector".to_string());
            };

            let mut args = middle.to_vec();
            args.extend(tail.iter().cloned());
            call_function(func, &args)
        })),
    );
    repl_env.borrow_mut().set(
        "map",
        Atom::Function(Rc::new(|atoms| -> Result<Atom, String> {
            let [func, seq] = atoms else {
                return Err("map needs a function and a list".to_string());
            };

            let (Atom::List(items) | Atom::Vector(items)) = seq else {
                return Err("map's second argument must be a list or vector".to_string());
            };

            let results = items
                .iter()
                .map(|item| call_function(func, std::slice::from_ref(item)))
                .collect::<Result<Vec<Atom>, String>>()?;

            Ok(Atom::List(Rc::from(results)))
        })),
    );

    for line in PRELUDE.lines() {
        if !line.is_empty() {
            let _ = rep(line, &repl_env);
        }
    }

    let args: Vec<String> = args().skip(1).collect();
    repl_env.borrow_mut().set(
        "*ARGV*",
        Atom::List(Rc::from(
            args.iter()
                .skip(1) // skip the filename too
                .map(|s| Atom::Str(Rc::from(s.as_str())))
                .collect::<Vec<Atom>>(),
        )),
    );

    if let Some(filename) = args.first() {
        let _ = rep(&format!(r#"(load-file "{filename}")"#), &repl_env);
        return;
    }

    while let Some(ref line) = readline("user> ") {
        if !line.is_empty() {
            match rep(line, &repl_env) {
                Ok(response) => println!("{response}"),
                Err(err) => println!("error: {err}"),
            }
        }
    }
}
