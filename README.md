After having finished [Make-A-Lisp](https://github.com/kanaka/mal) in Python, I decided to try to implement a genuinely good version in Rust. I try to avoid as many external inputs as necessary, except for the bare basics like `rustyline` for collecting user input in a nice way.

`legacy` contains the old project, back when it was being run through MAL's tests. Each step is a separate binary. `src` contains the current version, where the code has been refactored, neatened up, optimized, and restructured to make a genuinely good Lisp implementation. There is no guarantee that `src` will pass MAL tests anymore; it is its own language.

I have followed MAL only up to the point of self-hosting. I have decided not to implement `meta` and `with-meta` since I find those to be bad coding practices. Invisible metadata that can not be detected with `=` is extremely problematic and it muddles both the implementing code and the code that uses it.
