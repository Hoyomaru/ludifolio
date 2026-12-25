// ライブラリの表紙の置き場（メモリー）。GPUI の決まりのままだと、一度見えた画像を元の大きさのまま持ち続けるので、
// 最近見えたものだけを残し、古いものは手放す（また見えたら、ファイルから読み直す）

use gpui_kit::{App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage, Resource, Window};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// 持っておく数。1 枚は 560×420 ほどで約 1 MB。一度に見えるのは多くても数十枚
const KEEP: usize = 120;

/// 使った順を覚えて、上限を超えたら、使っていないものから外す
struct Recent<K, V> {
    items: HashMap<K, (V, u64)>,
    tick: u64,
    keep: usize,
}

impl<K: Hash + Eq + Clone, V> Recent<K, V> {
    fn new(keep: usize) -> Self {
        Recent {
            items: HashMap::new(),
            tick: 0,
            keep,
        }
    }

    /// key のもの（なければ make で作る）と、はみ出して外したもの
    fn get(&mut self, key: &K, make: impl FnOnce() -> V) -> (&V, Option<V>) {
        self.tick += 1;
        let tick = self.tick;
        let mut out = None;
        if !self.items.contains_key(key) {
            if self.items.len() >= self.keep
                && let Some(oldest) = self.items.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| k.clone())
            {
                out = self.items.remove(&oldest).map(|(v, _)| v);
            }
            self.items.insert(key.clone(), (make(), tick));
        }
        let it = self.items.get_mut(key).expect("今入れた");
        it.1 = tick;
        (&it.0, out)
    }
}

pub struct CoverCache(Recent<Resource, ImageCacheItem>);

impl CoverCache {
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| CoverCache(Recent::new(KEEP)))
    }
}

impl ImageCache for CoverCache {
    fn load(&mut self, resource: &Resource, window: &mut Window, cx: &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let (item, old) = self.0.get(resource, || ImageCacheItem::new(resource, cx));
        let image = item.use_image(window);
        // 窓（GPU）が持っている写しも手放す
        if let Some(Ok(old)) = old.and_then(|o| o.get()) {
            cx.drop_image(old, Some(window));
        }
        image
    }
}

#[cfg(test)]
mod tests {
    use super::Recent;

    #[test]
    fn keeps_recently_used() {
        let mut r = Recent::new(2);
        assert_eq!(r.get(&"a", || 1), (&1, None));
        assert_eq!(r.get(&"b", || 2), (&2, None));
        // a を使ったので、次にはみ出すのは b
        assert_eq!(r.get(&"a", || 9), (&1, None));
        assert_eq!(r.get(&"c", || 3), (&3, Some(2)));
        assert_eq!(r.get(&"b", || 4), (&4, Some(1)));
        assert_eq!(r.items.len(), 2);
    }
}
