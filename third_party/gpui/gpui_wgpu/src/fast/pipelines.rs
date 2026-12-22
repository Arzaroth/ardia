use std::{
    cell::Cell,
    sync::{Arc, LazyLock},
};
#[cfg(not(target_family = "wasm"))]
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread::JoinHandle,
};

#[cfg(not(target_family = "wasm"))]
type Build<T> = Box<dyn FnOnce() -> T + Send>;
#[cfg(target_family = "wasm")]
type Build<T> = Box<dyn FnOnce() -> T>;

type Deferred<T> = Arc<LazyLock<T, Build<T>>>;
pub(crate) type DeferredPipeline = Deferred<wgpu::RenderPipeline>;
pub(crate) type DeferredShader = Deferred<wgpu::ShaderModule>;

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

pub fn pipelines_built_on_this_thread() -> usize {
    BUILT.get()
}

#[derive(Clone)]
pub(crate) struct Shaders {
    pub(crate) main: DeferredShader,
    pub(crate) subpixel: Option<DeferredShader>,
}

pub(crate) fn deferred_shader(
    device: &wgpu::Device,
    label: &'static str,
    source: &'static str,
) -> DeferredShader {
    let device = device.clone();
    Arc::new(LazyLock::new(Box::new(move || {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: crate::fast::rounded_clip::shader_source(source),
        })
    })))
}

pub(crate) fn deferred_pipeline(build: Build<wgpu::RenderPipeline>) -> DeferredPipeline {
    Arc::new(LazyLock::new(Box::new(move || {
        BUILT.set(BUILT.get() + 1);
        build()
    })))
}

#[cfg(not(target_family = "wasm"))]
pub(crate) struct Warmup {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

#[cfg(not(target_family = "wasm"))]
impl Warmup {
    pub(crate) fn start(backend: wgpu::Backend, pipelines: Vec<DeferredPipeline>) -> Option<Self> {
        if backend != wgpu::Backend::Vulkan {
            return None;
        }
        Self::spawn(pipelines, None)
    }

    pub(crate) fn restart(self, pipelines: Vec<DeferredPipeline>) -> Option<Self> {
        self.stop.store(true, Ordering::Relaxed);
        Self::spawn(pipelines, Some(self))
    }

    fn spawn(pipelines: Vec<DeferredPipeline>, previous: Option<Self>) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker = std::thread::Builder::new()
            .name("gpui pipelines".into())
            .spawn({
                let stop = Arc::clone(&stop);
                move || {
                    drop(previous);
                    for pipeline in &pipelines {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        LazyLock::force(pipeline);
                    }
                }
            })
            .inspect_err(|error| log::warn!("GPU pipelines build on first use: {error}"))
            .ok()?;
        Some(Self {
            stop,
            worker: Some(worker),
        })
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for Warmup {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("the GPU pipeline worker panicked");
        }
    }
}
