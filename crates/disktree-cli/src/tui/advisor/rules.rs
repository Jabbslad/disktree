//! Name and age heuristics, not permission to remove anything.
use super::Kind;
use disktree_core::classify::{Category, Reclaim, reclaim_of};
use disktree_scanner::{NodeId, NodeKind, TreeArena};

pub(super) const DAY: u64 = 86_400;
#[derive(Clone, Copy, Default)]
pub(super) struct Context {
    downloads: bool,
    temporary: bool,
    cache: bool,
    cargo: bool,
    registry: bool,
    pacman: bool,
    comfy: bool,
    render_temp: bool,
    ollama: bool,
}
impl Context {
    pub(super) fn below(self, name: &str) -> Self {
        let temp = matches!(name, "tmp" | ".tmp" | "temp" | "Temp");
        Self {
            downloads: self.downloads || name.eq_ignore_ascii_case("downloads"),
            temporary: self.temporary || temp,
            cache: matches!(name, ".cache" | "cache" | "Caches"),
            cargo: name == ".cargo",
            registry: self.cargo && name == "registry",
            pacman: name == "pacman",
            comfy: name.eq_ignore_ascii_case("ComfyUI"),
            render_temp: self.render_temp || (self.comfy && temp),
            ollama: name == ".ollama",
        }
    }
    pub(super) fn folder(
        self,
        tree: &TreeArena,
        parent: NodeId,
        id: NodeId,
        name: &str,
    ) -> Option<Kind> {
        let contains = |dir, file: &str| {
            tree.child_entries(dir).any(|(_, node, label)| {
                node.kind() == NodeKind::File
                    && !node.read_error()
                    && label == file
            })
        };
        if matches!(name, ".Trashes" | ".Trash" | "Trash" | "$RECYCLE.BIN")
            || name.starts_with(".Trash-")
        {
            return Some(Kind::Trash);
        }
        if (self.cache && name == "huggingface")
            || (self.ollama && name == "models")
        {
            return Some(Kind::Models);
        }
        if (self.cache
            && matches!(
                name,
                "pip"
                    | "uv"
                    | "go-build"
                    | "yarn"
                    | "npm"
                    | "pnpm"
                    | "pypoetry"
                    | "bun"
            ))
            || (self.registry && name == "cache")
            || (self.pacman && name == "pkg")
            || matches!(name, "_cacache" | ".pnpm-store" | "npm-cache")
        {
            return Some(Kind::Packages);
        }
        if name == ".venv" && contains(id, "pyvenv.cfg") {
            return Some(Kind::Dependencies);
        }
        match reclaim_of(name, Category::Other, |file| contains(parent, file)) {
            Some(Reclaim::BuildOutput) => Some(Kind::Build),
            Some(Reclaim::Reinstallable) => Some(Kind::Dependencies),
            Some(Reclaim::Trash) => Some(Kind::Trash),
            // Avoid proposing the entire cache root, especially with models or
            // package stores inside. Rank individual application folders instead.
            _ if matches!(name, ".cache" | "Caches" | "cache" | "pacman") => {
                None
            }
            _ if self.cache
                || matches!(
                    name,
                    ".ccache" | ".sccache" | "GPUCache" | "Code Cache"
                ) =>
            {
                Some(Kind::Caches)
            }
            _ => None,
        }
    }
    pub(super) fn file(
        self,
        name: &str,
        len: u64,
        age: Option<u64>,
    ) -> Option<Kind> {
        let days = age? / DAY;
        let partial = name.rsplit_once('.').is_some_and(|(_, ext)| {
            ["part", "crdownload", "incomplete", "partial"]
                .iter()
                .any(|ending| ext.eq_ignore_ascii_case(ending))
        });
        if days >= 7 && self.render_temp {
            return Some(Kind::Renders);
        }
        if days >= 7 && (partial || self.temporary) {
            return Some(Kind::Temporary);
        }
        if days >= 30 && self.downloads {
            return Some(Kind::Downloads);
        }
        if days >= 180 && len >= 1 << 30 {
            return Some(Kind::Old);
        }
        None
    }
}
