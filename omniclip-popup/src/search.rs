use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use omniclip_shared::models::ItemMeta;

/// Búsqueda fuzzy sobre los items (título + tags, sin content payload).
/// El servidor (daemon) ya filtra por contenido vía IPC Search; este
/// reranker local solo necesita metadata para ordenar resultados.
pub struct FuzzySearch {
    matcher: SkimMatcherV2,
}

impl FuzzySearch {
    pub fn new() -> Self {
        Self {
            matcher: SkimMatcherV2::default(),
        }
    }

    /// Buscar en items, retornar ordenados por score.
    /// El matching se hace sobre título + tags (sin el content,
    /// que el daemon ya evaluó).
    pub fn search(&self, items: &[ItemMeta], query: &str) -> Vec<ItemMeta> {
        if query.is_empty() {
            return items.to_vec();
        }

        let mut scored: Vec<(usize, i64)> = items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                let haystack = format!("{} {}", item.title, item.tags.join(" "));
                self.matcher
                    .fuzzy_match(&haystack, query)
                    .map(|score| (idx, score))
            })
            .collect();

        scored.sort_by_key(|(_, score)| -(*score));
        scored
            .into_iter()
            .map(|(idx, _)| items[idx].clone())
            .collect()
    }
}
