//! 把「尚未在本机的文件」拖到访达：macOS 文件承诺（NSFilePromiseProvider）。
//!
//! 拖动时只提供文件名与类型，用户松手后系统才给出目标路径并要求写入，因此不需要预先下载或临时副本。
//! 目前只实现 macOS；其他平台的命令会直接返回错误。
//! 本模块只负责系统交互，不依赖业务代码：写入动作由 [`PromiseSpec::write`] 提供，完成后通过 [`Completion`] 通知系统。

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::PathBuf;
use std::sync::Arc;

/// 写入失败的原因；取消使用系统约定的错误码，访达不会为此弹出错误提示
#[derive(Debug, Clone, PartialEq)]
pub enum WriteError {
    Cancelled,
    Failed(String),
}

pub type WriteResult = Result<(), WriteError>;

/// 写入完成的通知。系统要求必须且只能回调一次，否则访达会一直等待：
/// `finish` 消费自身保证不会重复；未调用就被丢弃（任务 panic、运行时退出）时自动按失败通知。
pub struct Completion(Option<Box<dyn FnOnce(WriteResult) + Send>>);

impl Completion {
    pub fn new(f: impl FnOnce(WriteResult) + Send + 'static) -> Self {
        Self(Some(Box::new(f)))
    }

    pub fn finish(mut self, result: WriteResult) {
        if let Some(f) = self.0.take() {
            f(result);
        }
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f(Err(WriteError::Failed("下载任务异常中断".into())));
        }
    }
}

/// 一个被拖动的文件或文件夹
#[derive(Clone)]
pub struct PromiseSpec {
    /// 建议的文件名；目标位置有同名文件时系统可能改名，必须以 write 收到的路径为准
    pub name: String,
    pub is_dir: bool,
    /// 用户松手后在后台线程调用，参数为系统指定的完整目标路径；应尽快返回，在异步任务中写入
    pub write: Arc<dyn Fn(PathBuf, Completion) + Send + Sync>,
}

#[cfg(target_os = "macos")]
pub use macos::start_drag;

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource,
        NSEvent, NSEventModifierFlags, NSEventType, NSFilePromiseProvider, NSFilePromiseProviderDelegate, NSWindow,
        NSWorkspace,
    };
    use objc2_foundation::{
        NSArray, NSDictionary, NSError, NSLocalizedDescriptionKey, NSOperationQueue, NSPoint, NSRect, NSSize,
        NSString, NSURL,
    };

    use super::{Completion, PromiseSpec, WriteError, WriteResult};

    /// 通用类型标识：具体格式由文件名的扩展名决定
    const UTI_FILE: &str = "public.data";
    const UTI_FOLDER: &str = "public.folder";
    /// NSCocoaErrorDomain 下的 NSUserCancelledError
    const COCOA_DOMAIN: &str = "NSCocoaErrorDomain";
    const USER_CANCELLED: isize = 3072;
    const ERROR_DOMAIN: &str = "com.mdroids.file-drag";
    /// 拖动图标尺寸，以及多项时相邻图标的错位（最多错开 MAX_STACK 层）
    const ICON_SIZE: f64 = 32.0;
    const STACK_OFFSET: f64 = 4.0;
    const MAX_STACK: usize = 4;

    struct PromiseIvars {
        spec: PromiseSpec,
        /// 写入回调所在的后台队列；不提供时系统会使用主队列，阻塞界面
        queue: Retained<NSOperationQueue>,
    }

    define_class!(
        // SAFETY: NSObject 没有子类化限制；类未实现 Drop。
        // 写入回调发生在后台队列，因此不是 MainThreadOnly，ivars 均为 Send + Sync。
        #[unsafe(super(NSObject))]
        #[name = "MDroidsFilePromiseDelegate"]
        #[ivars = PromiseIvars]
        struct PromiseDelegate;

        unsafe impl NSObjectProtocol for PromiseDelegate {}

        unsafe impl NSFilePromiseProviderDelegate for PromiseDelegate {
            #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
            fn file_name(&self, _provider: &NSFilePromiseProvider, _file_type: &NSString) -> Retained<NSString> {
                NSString::from_str(&self.ivars().spec.name)
            }

            #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
            fn write_promise(
                &self,
                _provider: &NSFilePromiseProvider,
                url: &NSURL,
                handler: &DynBlock<dyn Fn(*mut NSError)>,
            ) {
                let block = SendBlock(handler.copy());
                let completion = Completion::new(move |r| block.call(r));
                match url.path() {
                    Some(p) => (self.ivars().spec.write)(PathBuf::from(p.to_string()), completion),
                    None => completion.finish(Err(WriteError::Failed("系统未提供有效的保存路径".into()))),
                }
            }

            #[unsafe(method_id(operationQueueForFilePromiseProvider:))]
            fn operation_queue(&self, _provider: &NSFilePromiseProvider) -> Retained<NSOperationQueue> {
                self.ivars().queue.clone()
            }
        }
    );

    impl PromiseDelegate {
        fn new(spec: PromiseSpec, queue: Retained<NSOperationQueue>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(PromiseIvars { spec, queue });
            // SAFETY: NSObject 的 init 签名正确
            unsafe { msg_send![super(this), init] }
        }
    }

    /// 系统的完成回调；已复制到堆上，可在写入任务所在线程调用
    struct SendBlock(RcBlock<dyn Fn(*mut NSError)>);
    // SAFETY: AppKit 允许在任意线程调用该完成回调；Completion 保证只移动并调用一次，不会并发访问
    unsafe impl Send for SendBlock {}

    impl SendBlock {
        fn call(&self, result: WriteResult) {
            match result {
                Ok(()) => self.0.call((std::ptr::null_mut(),)),
                Err(e) => self.0.call((Retained::as_ptr(&ns_error(&e)).cast_mut(),)),
            }
        }
    }

    fn ns_error(e: &WriteError) -> Retained<NSError> {
        let (domain, code, text) = match e {
            WriteError::Cancelled => (COCOA_DOMAIN, USER_CANCELLED, "已取消"),
            WriteError::Failed(msg) => (ERROR_DOMAIN, 1, msg.as_str()),
        };
        let text = NSString::from_str(text);
        let value: &AnyObject = &text;
        // SAFETY: NSLocalizedDescriptionKey 为系统常量，对应的值按约定是 NSString
        unsafe {
            let info = NSDictionary::from_slices(&[NSLocalizedDescriptionKey], &[value]);
            NSError::errorWithDomain_code_userInfo(&NSString::from_str(domain), code, Some(&info))
        }
    }

    /// 创建文件承诺。provider 对 delegate 是弱引用，而写入可能发生在拖拽结束之后，
    /// 因此借 userInfo（强引用）让 delegate 与 provider 同寿命；delegate 不反向持有 provider，不会循环引用。
    pub(super) fn make_provider(spec: PromiseSpec, queue: &Retained<NSOperationQueue>) -> Retained<NSFilePromiseProvider> {
        let uti = NSString::from_str(if spec.is_dir { UTI_FOLDER } else { UTI_FILE });
        let delegate = PromiseDelegate::new(spec, queue.clone());
        let provider = NSFilePromiseProvider::initWithFileType_delegate(
            NSFilePromiseProvider::alloc(),
            &uti,
            ProtocolObject::from_ref(&*delegate),
        );
        // SAFETY: userInfo 可为任意对象，这里只用于延长 delegate 的生命周期
        unsafe { provider.setUserInfo(Some(&delegate)) };
        provider
    }

    define_class!(
        // SAFETY: NSObject 没有子类化限制；类未实现 Drop
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "MDroidsFileDragSource"]
        struct DragSource;

        unsafe impl NSObjectProtocol for DragSource {}

        unsafe impl NSDraggingSource for DragSource {
            /// 只允许拖到其他应用并复制；本应用内返回 None，拖回自己的窗口不会触发上传
            #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
            fn operation_mask(&self, _session: &NSDraggingSession, context: NSDraggingContext) -> NSDragOperation {
                if context == NSDraggingContext::OutsideApplication {
                    NSDragOperation::Copy
                } else {
                    NSDragOperation::None
                }
            }
        }
    );

    impl DragSource {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            // SAFETY: NSObject 的 init 签名正确
            unsafe { msg_send![super(this), init] }
        }
    }

    /// 在窗口当前鼠标位置发起拖拽，必须在主线程调用。
    /// 返回 false 表示鼠标已松开：前端经 IPC 通知有延迟，此时再发起会让拖拽图标粘在鼠标上。
    ///
    /// # Safety
    /// `ns_window` 必须指向有效的 NSWindow，且在调用期间保持存活。
    pub unsafe fn start_drag(ns_window: *mut c_void, specs: Vec<PromiseSpec>) -> Result<bool, String> {
        let mtm = MainThreadMarker::new().ok_or("拖拽必须在主线程发起")?;
        if NSEvent::pressedMouseButtons() & 1 == 0 {
            return Ok(false);
        }
        // SAFETY: 由调用方保证指针有效
        let window = unsafe { ns_window.cast::<NSWindow>().as_ref() }.ok_or("窗口不可用")?;
        let view = window.contentView().ok_or("窗口内容不可用")?;
        let at = window.mouseLocationOutsideOfEventStream();

        let queue = NSOperationQueue::new();
        let items: Vec<_> = specs.into_iter().enumerate().map(|(i, spec)| make_item(spec, &queue, at, i)).collect();

        // IPC 到达时原始鼠标事件已处理完，按当前位置补一个拖动事件作为拖拽起点
        let timestamp = NSApplication::sharedApplication(mtm).currentEvent().map_or(0.0, |e| e.timestamp());
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseDragged,
            at,
            NSEventModifierFlags::empty(),
            timestamp,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .ok_or("无法创建拖拽事件")?;

        let source = DragSource::new(mtm);
        // 拖拽会话在进行期间持有 source 与全部拖动项
        view.beginDraggingSessionWithItems_event_source(
            &NSArray::from_retained_slice(&items),
            &event,
            ProtocolObject::from_ref(&*source),
        );
        Ok(true)
    }

    fn make_item(
        spec: PromiseSpec,
        queue: &Retained<NSOperationQueue>,
        at: NSPoint,
        index: usize,
    ) -> Retained<NSDraggingItem> {
        // 远端文件没有本地路径，按扩展名取系统图标
        let ext = if spec.is_dir {
            UTI_FOLDER.to_string()
        } else {
            Path::new(&spec.name).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
        };
        #[allow(deprecated)] // 替代接口 iconForContentType 需额外引入 UniformTypeIdentifiers 绑定
        let icon = NSWorkspace::sharedWorkspace().iconForFileType(&NSString::from_str(&ext));
        let shift = index.min(MAX_STACK) as f64 * STACK_OFFSET;
        let frame = NSRect::new(
            NSPoint::new(at.x - ICON_SIZE / 2.0 + shift, at.y - ICON_SIZE / 2.0 - shift),
            NSSize::new(ICON_SIZE, ICON_SIZE),
        );
        let provider = make_provider(spec, queue);
        let item =
            NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*provider));
        let contents: &AnyObject = &icon;
        // SAFETY: NSImage 是 contents 支持的类型
        unsafe { item.setDraggingFrame_contents(frame, Some(contents)) };
        item
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 正常完成只通知一次；未完成就丢弃时按失败通知，避免访达一直等待
    #[test]
    fn completion_notifies_exactly_once() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let make = || {
            let log = log.clone();
            Completion::new(move |r| log.lock().unwrap().push(r))
        };
        make().finish(Ok(()));
        assert_eq!(*log.lock().unwrap(), vec![Ok(())]);
        make().finish(Err(WriteError::Cancelled));
        drop(make());
        let got = log.lock().unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[1], Err(WriteError::Cancelled));
        assert!(matches!(got[2], Err(WriteError::Failed(_))));
    }
}
