"""Generates crates/wm-api/src/methods.rs from shared/api/methods.go (migration helper)."""
import re

src = open("shared/api/methods.go", encoding="utf-8").read()
consts = re.findall(r'^\s*(Method\w+)\s*=\s*"([^"]+)"', src, re.M)
regs = re.findall(r"\{Name: (Method\w+), Agent: (true|false)\}", src)


def snake(n):
    n = n[len("Method"):]
    return re.sub(r"(?<!^)(?=[A-Z])", "_", n).upper()


out = [
    "//! Method registry (port of `shared/api/methods.go`). The daemon refuses to",
    "//! start when a method has no handler or a handler has no method.",
    "",
]
out += [f'pub const {snake(c)}: &str = "{v}";' for c, v in consts]
out += [
    "",
    "/// One method and whether an agent client may call it as well as the GUI.",
    "#[derive(Debug, Clone, Copy, PartialEq, Eq)]",
    "pub struct Method {",
    "    pub name: &'static str,",
    "    pub agent: bool,",
    "}",
    "",
    "/// Every daemon method, in registry order.",
    "pub const METHODS: &[Method] = &[",
]
out += [f"    Method {{ name: {snake(c)}, agent: {a} }}," for c, a in regs]
out += [
    "];",
    "",
    "/// Methods an agent client may call, in registry order.",
    "pub fn agent_methods() -> impl Iterator<Item = &'static Method> {",
    "    METHODS.iter().filter(|m| m.agent)",
    "}",
    "",
    "pub fn find_method(name: &str) -> Option<&'static Method> {",
    "    METHODS.iter().find(|m| m.name == name)",
    "}",
    "",
    "#[cfg(test)]",
    "mod tests {",
    "    use super::*;",
    "",
    "    #[test]",
    "    fn unique_and_permissions() {",
    "        let mut names: Vec<_> = METHODS.iter().map(|m| m.name).collect();",
    "        names.sort();",
    "        let n = names.len();",
    "        names.dedup();",
    "        assert_eq!(n, names.len());",
    f"        assert_eq!(n, {len(regs)});",
    "        assert!(!find_method(SETTINGS_GET).unwrap().agent);",
    "        assert!(find_method(APPS_LIST).unwrap().agent);",
    "    }",
    "}",
    "",
]
open("crates/wm-api/src/methods.rs", "w", encoding="utf-8").write("\n".join(out))
print(len(consts), len(regs))
