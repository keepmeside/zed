use crate::{App, EntityId, SharedString, SharedUri, Task};
use collections::FxHashSet;
use futures::{Future, TryFutureExt};

use std::cell::RefCell;
use std::fmt::Debug;
use std::hash::{BuildHasher, Hash};
use std::marker::PhantomData;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) struct CachedLoad<T> {
    state: Rc<RefCell<CachedLoadState<T>>>,
    // Keep the owner outside the state so publishing a result cannot cancel its own task.
    _task: Task<()>,
}

enum CachedLoadState<T> {
    Loading(FxHashSet<EntityId>),
    Loaded(T),
}

impl<T: Clone + Send + 'static> CachedLoad<T> {
    pub(crate) fn new(future: impl Future<Output = T> + Send + 'static, cx: &App) -> Self {
        let state = Rc::new(RefCell::new(CachedLoadState::Loading(FxHashSet::default())));
        let task = cx.background_executor().spawn(future);
        let task = cx.spawn({
            let state = Rc::downgrade(&state);
            async move |cx| {
                let result = task.await;
                let Some(state) = state.upgrade() else {
                    return;
                };
                let previous =
                    mem::replace(&mut *state.borrow_mut(), CachedLoadState::Loaded(result));
                let CachedLoadState::Loading(views) = previous else {
                    unreachable!("a cached load completes only once");
                };
                cx.update(|cx| {
                    for view in views {
                        cx.notify(view);
                    }
                });
            }
        });
        Self { state, _task: task }
    }

    pub(crate) fn get(&self) -> Option<T> {
        match &*self.state.borrow() {
            CachedLoadState::Loading(_) => None,
            CachedLoadState::Loaded(result) => Some(result.clone()),
        }
    }

    pub(crate) fn use_by(&self, view: EntityId) -> Option<T> {
        match &mut *self.state.borrow_mut() {
            CachedLoadState::Loading(views) => {
                views.insert(view);
                None
            }
            CachedLoadState::Loaded(result) => Some(result.clone()),
        }
    }
}

/// An enum representing
#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub enum Resource {
    /// This resource is at a given URI
    Uri(SharedUri),
    /// This resource is at a given path in the file system
    Path(Arc<Path>),
    /// This resource is embedded in the application binary
    Embedded(SharedString),
}

impl From<SharedUri> for Resource {
    fn from(value: SharedUri) -> Self {
        Self::Uri(value)
    }
}

impl From<PathBuf> for Resource {
    fn from(value: PathBuf) -> Self {
        Self::Path(value.into())
    }
}

impl From<Arc<Path>> for Resource {
    fn from(value: Arc<Path>) -> Self {
        Self::Path(value)
    }
}

/// A trait for asynchronous asset loading.
pub trait Asset: 'static {
    /// The source of the asset.
    type Source: Clone + Hash + Send;

    /// The loaded asset
    type Output: Clone + Send;

    /// Load the asset asynchronously
    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static;
}

/// An asset Loader which logs the [`Err`] variant of a [`Result`] during loading
pub enum AssetLogger<T> {
    #[doc(hidden)]
    _Phantom(PhantomData<T>, &'static dyn crate::seal::Sealed),
}

impl<T, R, E> Asset for AssetLogger<T>
where
    T: Asset<Output = Result<R, E>>,
    R: Clone + Send,
    E: Clone + Send + Debug,
{
    type Source = T::Source;

    type Output = T::Output;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let load = T::load(source, cx);
        load.inspect_err(|e| log::error!("Failed to load asset: {:?}", e))
    }
}

/// Use a quick, non-cryptographically secure hash function to get an identifier from data
pub fn hash<T: Hash>(data: &T) -> u64 {
    collections::FxBuildHasher.hash_one(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppContext, TestAppContext};
    use futures::channel::oneshot;
    use std::{
        cell::Cell,
        collections::VecDeque,
        hash::{Hash, Hasher},
        rc::Rc,
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[gpui::test]
    fn cached_load_caches_success_and_error(cx: &mut TestAppContext) {
        let successful_load =
            cx.update(|cx| CachedLoad::new(async { Ok::<_, &'static str>(42) }, cx));
        let failed_load =
            cx.update(|cx| CachedLoad::new(async { Err::<i32, _>("load failed") }, cx));

        assert_eq!(successful_load.get(), None);
        assert_eq!(failed_load.get(), None);

        cx.run_until_parked();

        assert_eq!(successful_load.get(), Some(Ok(42)));
        assert_eq!(successful_load.get(), Some(Ok(42)));
        assert_eq!(failed_load.get(), Some(Err("load failed")));
        assert_eq!(failed_load.get(), Some(Err("load failed")));
    }

    #[gpui::test]
    fn completed_load_without_subscribers_is_cached_and_deduplicated(cx: &mut TestAppContext) {
        let (sender, receiver) = oneshot::channel();
        let source = TestAssetSource::new(1, [receiver]);

        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);
        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);
        assert_eq!(source.load_count(), 1);

        assert!(sender.send(Ok(42)).is_ok());
        cx.run_until_parked();

        assert_eq!(
            cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)),
            Some(Ok(42))
        );
        assert_eq!(
            cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)),
            Some(Ok(42))
        );
        assert_eq!(source.load_count(), 1);
    }

    #[gpui::test]
    fn load_completion_notifies_each_observing_entity_once(cx: &mut TestAppContext) {
        let (sender, receiver) = oneshot::channel::<i32>();
        let load = cx.update(|cx| {
            CachedLoad::new(
                async move { receiver.await.expect("test sends a result") },
                cx,
            )
        });
        let first_notification_count = Rc::new(Cell::new(0));
        let second_notification_count = Rc::new(Cell::new(0));
        let (first_entity, second_entity) = cx.update(|cx| {
            let first_entity = cx.new(|_| ());
            let second_entity = cx.new(|_| ());
            cx.observe(&first_entity, {
                let first_notification_count = first_notification_count.clone();
                move |_, _| first_notification_count.set(first_notification_count.get() + 1)
            })
            .detach();
            cx.observe(&second_entity, {
                let second_notification_count = second_notification_count.clone();
                move |_, _| second_notification_count.set(second_notification_count.get() + 1)
            })
            .detach();
            (first_entity, second_entity)
        });

        assert_eq!(load.use_by(first_entity.entity_id()), None);
        assert_eq!(load.use_by(first_entity.entity_id()), None);
        assert_eq!(load.use_by(second_entity.entity_id()), None);

        assert!(sender.send(42).is_ok());
        cx.run_until_parked();

        assert_eq!(first_notification_count.get(), 1);
        assert_eq!(second_notification_count.get(), 1);
        assert_eq!(load.use_by(first_entity.entity_id()), Some(42));
        assert_eq!(load.use_by(second_entity.entity_id()), Some(42));
    }

    #[gpui::test]
    fn removing_pending_asset_cancels_it_and_replacement_ignores_stale_completion(
        cx: &mut TestAppContext,
    ) {
        let (stale_sender, stale_receiver) = oneshot::channel();
        let (replacement_sender, replacement_receiver) = oneshot::channel();
        let source = TestAssetSource::new(2, [stale_receiver, replacement_receiver]);

        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);
        assert_eq!(source.load_count(), 1);
        cx.run_until_parked();

        cx.update(|cx| cx.remove_asset::<TestAsset>(&source));
        assert!(!cx.update(|cx| cx.has_asset::<TestAsset>(&source)));
        cx.run_until_parked();
        assert!(stale_sender.send(Ok(1)).is_err());

        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);
        assert_eq!(source.load_count(), 2);

        assert!(replacement_sender.send(Err("replacement failed")).is_ok());
        cx.run_until_parked();

        assert_eq!(
            cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)),
            Some(Err("replacement failed"))
        );
        assert_eq!(source.load_count(), 2);
    }

    #[gpui::test]
    fn eviction_after_worker_completion_does_not_publish_into_replacement(cx: &mut TestAppContext) {
        let (sender, receiver) = oneshot::channel();
        let (replacement_sender, replacement_receiver) = oneshot::channel();
        let source = TestAssetSource::new(3, [receiver, replacement_receiver]);

        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);
        assert!(sender.send(Ok(1)).is_ok());
        while source.completion_count.load(Ordering::SeqCst) == 0 {
            assert!(cx.background_executor.tick());
        }
        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);

        cx.update(|cx| {
            cx.remove_asset::<TestAsset>(&source);
            assert_eq!(cx.fetch_asset::<TestAsset>(&source), None);
        });
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);

        assert!(replacement_sender.send(Ok(2)).is_ok());
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)),
            Some(Ok(2))
        );
        assert_eq!(source.load_count(), 2);
    }

    struct TestAsset;

    #[derive(Clone)]
    struct TestAssetSource {
        id: usize,
        load_count: Arc<AtomicUsize>,
        completion_count: Arc<AtomicUsize>,
        receivers: Arc<Mutex<VecDeque<oneshot::Receiver<Result<i32, &'static str>>>>>,
    }

    impl TestAssetSource {
        fn new(
            id: usize,
            receivers: impl IntoIterator<Item = oneshot::Receiver<Result<i32, &'static str>>>,
        ) -> Self {
            Self {
                id,
                load_count: Arc::new(AtomicUsize::new(0)),
                completion_count: Arc::new(AtomicUsize::new(0)),
                receivers: Arc::new(Mutex::new(receivers.into_iter().collect())),
            }
        }

        fn load_count(&self) -> usize {
            self.load_count.load(Ordering::SeqCst)
        }
    }

    impl Hash for TestAssetSource {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.id.hash(state);
        }
    }

    impl Asset for TestAsset {
        type Source = TestAssetSource;
        type Output = Result<i32, &'static str>;

        fn load(
            source: Self::Source,
            _cx: &mut App,
        ) -> impl Future<Output = Self::Output> + Send + 'static {
            source.load_count.fetch_add(1, Ordering::SeqCst);
            let receiver = source
                .receivers
                .lock()
                .expect("test receiver mutex should not be poisoned")
                .pop_front()
                .expect("each test load should have a receiver");
            async move {
                let result = match receiver.await {
                    Ok(result) => result,
                    Err(_) => Err("cancelled"),
                };
                source.completion_count.fetch_add(1, Ordering::SeqCst);
                result
            }
        }
    }

    mod image_eviction {
        use super::*;
        use crate::{
            AnyWindowHandle, Context, Image, ImageEviction, ImageFormat, ImageSource,
            ImgResourceLoader, IntoElement, ParentElement, Render, Styled, Window,
            WindowVisibility, div, img, px,
        };

        struct ImagesView {
            images: Vec<Arc<Image>>,
        }

        impl Render for ImagesView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().children(
                    self.images
                        .iter()
                        .map(|image| img(image.clone()).size(px(10.))),
                )
            }
        }

        fn svg_image(color: &str) -> Arc<Image> {
            Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="{color}"/></svg>"#
                )
                .into_bytes(),
            ))
        }

        fn cached(cx: &mut TestAppContext, image: &Arc<Image>) -> bool {
            cx.update(|cx| ImageSource::Image(image.clone()).is_asset_cached(cx))
        }

        fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
            cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                .expect("window is open");
        }

        /// A window showing `images`, drawn again once they have loaded.
        fn window_showing(
            cx: &mut TestAppContext,
            images: Vec<Arc<Image>>,
        ) -> crate::WindowHandle<ImagesView> {
            let window = cx.add_window(|_, _| ImagesView { images });
            cx.run_until_parked();
            draw(cx, window.into());
            window
        }

        fn show(
            cx: &mut TestAppContext,
            window: crate::WindowHandle<ImagesView>,
            images: Vec<Arc<Image>>,
        ) {
            window
                .update(cx, |view, _, cx| {
                    view.images = images;
                    cx.notify();
                })
                .expect("window is open");
            draw(cx, window.into());
        }

        #[gpui::test]
        fn evicts_images_unused_since_epoch(cx: &mut TestAppContext) {
            let (used, unused) = (svg_image("red"), svg_image("blue"));
            let window = window_showing(cx, vec![used.clone(), unused.clone()]);
            assert!(cached(cx, &used) && cached(cx, &unused));

            let epoch = cx.update(|cx| cx.begin_asset_epoch());
            show(cx, window, vec![used.clone()]);
            let eviction = cx.update(|cx| cx.evict_images_unused_since(epoch, true));
            // A 4-unit SVG decodes at twice its size: 8 × 8 × 4 bytes.
            assert_eq!(
                eviction,
                ImageEviction::Done {
                    images: 1,
                    bytes: 256
                }
            );
            assert!(cached(cx, &used));
            assert!(!cached(cx, &unused));

            // The evicted image loads again the next time a frame draws it.
            show(cx, window, vec![used.clone(), unused.clone()]);
            cx.run_until_parked();
            assert!(cached(cx, &unused));
        }

        #[gpui::test]
        fn trim_without_a_frame_evicts_nothing(cx: &mut TestAppContext) {
            let (first, second) = (svg_image("red"), svg_image("blue"));
            let window = window_showing(cx, vec![first.clone(), second.clone()]);
            let epoch = cx.update(|cx| cx.begin_asset_epoch());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Waiting
            );
            // A second epoch before any frame waits too.
            let later = cx.update(|cx| cx.begin_asset_epoch());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(later, false)),
                ImageEviction::Waiting
            );
            assert!(cached(cx, &first) && cached(cx, &second));
            // Once the window has drawn past the epoch, what it still shows stays.
            draw(cx, window.into());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Done {
                    images: 0,
                    bytes: 0
                }
            );
            assert!(cached(cx, &first) && cached(cx, &second));
        }

        #[gpui::test]
        fn undrawn_window_blocks_eviction(cx: &mut TestAppContext) {
            let (shown, other) = (svg_image("red"), svg_image("blue"));
            let drawing = window_showing(cx, vec![shown.clone()]);
            let covered = window_showing(cx, vec![other.clone()]);
            let epoch = cx.update(|cx| cx.begin_asset_epoch());
            draw(cx, drawing.into());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Waiting
            );
            assert!(cached(cx, &other));

            // Under pressure only windows someone can see are waited for.
            cx.test_window(covered.into())
                .simulate_visibility_change(WindowVisibility::Hidden);
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Waiting
            );
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, false)),
                ImageEviction::Done {
                    images: 1,
                    bytes: 256
                }
            );
            assert!(cached(cx, &shown));
            assert!(!cached(cx, &other));
        }

        #[gpui::test]
        fn ordered_out_window_does_not_block_eviction(cx: &mut TestAppContext) {
            let (shown, unused) = (svg_image("red"), svg_image("blue"));
            let drawing = window_showing(cx, vec![shown.clone(), unused.clone()]);
            let never_drawn = cx.add_window(|_, _| ImagesView { images: Vec::new() });
            cx.update_window(never_drawn.into(), |_, window, _| {
                window.last_drawn_epoch = None;
            })
            .expect("window is open");
            let ordered_out = cx.add_window(|_, _| ImagesView { images: Vec::new() });
            cx.test_window(ordered_out.into())
                .simulate_ordered_in(false);

            let epoch = cx.update(|cx| cx.begin_asset_epoch());
            show(cx, drawing, vec![shown.clone()]);
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Done {
                    images: 1,
                    bytes: 256
                }
            );
            assert!(cached(cx, &shown));
            assert!(!cached(cx, &unused));

            // Ordered in again, the window blocks until it draws.
            cx.test_window(ordered_out.into()).simulate_ordered_in(true);
            let next = cx.update(|cx| cx.begin_asset_epoch());
            draw(cx, drawing.into());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(next, true)),
                ImageEviction::Waiting
            );
        }

        #[gpui::test]
        fn loading_image_is_not_evicted(cx: &mut TestAppContext) {
            let missing = Resource::Embedded("missing-picture.svg".into());
            assert!(
                cx.update(|cx| cx.fetch_asset::<ImgResourceLoader>(&missing))
                    .is_none()
            );
            let epoch = cx.update(|cx| cx.begin_asset_epoch());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Done {
                    images: 0,
                    bytes: 0
                }
            );
            assert!(cx.update(|cx| cx.has_asset::<ImgResourceLoader>(&missing)));

            // Loaded (here as an error), it goes; an error frees no pixels.
            cx.run_until_parked();
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Done {
                    images: 1,
                    bytes: 0
                }
            );
            assert!(!cx.update(|cx| cx.has_asset::<ImgResourceLoader>(&missing)));
        }

        #[gpui::test]
        fn non_image_assets_are_kept(cx: &mut TestAppContext) {
            let (sender, receiver) = oneshot::channel();
            let source = TestAssetSource::new(7, [receiver]);
            assert_eq!(cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)), None);
            assert!(sender.send(Ok(1)).is_ok());
            cx.run_until_parked();
            let epoch = cx.update(|cx| cx.begin_asset_epoch());
            assert_eq!(
                cx.update(|cx| cx.evict_images_unused_since(epoch, true)),
                ImageEviction::Done {
                    images: 0,
                    bytes: 0
                }
            );
            assert!(cx.update(|cx| cx.has_asset::<TestAsset>(&source)));
            assert_eq!(
                cx.update(|cx| cx.fetch_asset::<TestAsset>(&source)),
                Some(Ok(1))
            );
        }
    }
}
