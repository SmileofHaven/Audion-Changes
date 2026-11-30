// =============================================================================
// Windows Widgets Board provider
// =============================================================================
// design: mirrors integrations/smtc.rs -- this module is intentionally dumb.
// It exposes a toggle (widget_set_enabled) and a data push (widget_push_now_playing),
// both driven by the same now-playing state that already feeds SMTC/tray.
//
// LIFECYCLE
//   enabled  -> spawn a dedicated OS thread; CoInitializeEx (STA); register
//               an IClassFactory for our CLSID via CoRegisterClassObject;
//               pump messages until told to stop.
//   disabled -> CoRevokeClassObject; post WM_QUIT to the pump thread; join it.
//
// The CLSID is declared unconditionally in AppxManifest.xml.template -- that's
// static, package-time. What this module toggles at runtime is whether a
// live class factory answers for that CLSID. When disabled, Windows can't
// activate the provider and the Widgets Board shows its normal "not
// available" placeholder -- that's expected, not an error state to fight.
//
// PREREQUISITE: this module only compiles once
// src-tauri/vendor/winmd/Microsoft.WindowsAppSDK.Widgets.winmd is in place
// (see vendor/winmd/README.md) and build.rs has generated the bindings.
// =============================================================================

use tauri::{AppHandle, Manager};

// Generated via uuid4 and hardcoded here -- must match the CLSID in
// AppxManifest.xml.template exactly (both the com:Class Id and the
// uap3:AppExtension's CLSID property). Do not regenerate this once shipped;
// it's how Windows identifies this provider across app updates.
pub const WIDGET_PROVIDER_CLSID: &str = "55DB1861-7616-460D-89DF-5C30DE137F7B";

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::WIDGET_PROVIDER_CLSID;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Mutex, OnceLock};
    use std::thread::JoinHandle;
    use tauri::{AppHandle, Emitter, Manager};

    use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, LPARAM, WPARAM};
    use windows::Win32::System::Com::{
        CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject, CoUninitialize,
        IClassFactory, IClassFactory_Impl, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
        REGCLS_MULTIPLEUSE,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_QUIT,
    };
    use windows_core::{implement, Interface, Ref, BOOL, GUID, HSTRING};

    // Now that Microsoft.Windows.Widgets.winmd is vendored (see
    // vendor/winmd/README.md), build.rs generates real bindings into
    // OUT_DIR/widgets_bindings.rs. Pull them in here.
    //
    // build.rs strips the file's own leading `#![allow(...)]` lines before
    // we get here (inner attributes don't survive an include!() nested
    // inside this mod -- see strip_leading_inner_attributes in build.rs for
    // why). This outer #[allow(...)] replaces them. The generated names
    // mirror the WinRT/.winmd metadata verbatim by design -- renaming them
    // would break the mapping back to the source API, so the lints are
    // suppressed rather than "fixed" in code that's regenerated every build.
    #[allow(
        non_snake_case,
        non_camel_case_types,
        non_upper_case_globals,
        dead_code,
        unused_variables,
        unused_imports
    )]
    mod bindings {
        include!(concat!(env!("OUT_DIR"), "/widgets_bindings.rs"));
    }
    use bindings::Microsoft::Windows::Widgets::Providers::{
        IWidgetProvider, IWidgetProvider_Impl, WidgetActionInvokedArgs, WidgetContext,
        WidgetContextChangedArgs, WidgetManager, WidgetUpdateRequestOptions,
    };

    pub struct WidgetProviderState {
        enabled: AtomicBool,
        worker: Mutex<Option<WorkerHandle>>,
    }

    struct WorkerHandle {
        shutdown_tx: mpsc::Sender<()>,
        join: JoinHandle<()>,
        // The pump thread's OS thread id, captured after it successfully
        // registers. PostThreadMessageW(WM_QUIT) needs this to actually
        // wake a blocked GetMessageW call -- the shutdown channel alone
        // can't interrupt it.
        thread_id: u32,
    }

    impl WidgetProviderState {
        pub fn uninitialized() -> Self {
            Self {
                enabled: AtomicBool::new(false),
                worker: Mutex::new(None),
            }
        }

        pub fn is_enabled(&self) -> bool {
            self.enabled.load(Ordering::SeqCst)
        }
    }

    // App-wide handle to the now-playing state we push into widget content.
    // Set once at startup via `bind_now_playing_source`; read by the worker
    // thread whenever the Widgets Board asks for a refresh or we're told
    // playback state changed.
    static NOW_PLAYING: OnceLock<Mutex<NowPlaying>> = OnceLock::new();

    // AppHandle captured at init() so OnActionInvoked -- which runs on the
    // widget provider's own STA thread with no Tauri command context -- can
    // still emit into the same "smtc://event" channel that SMTC and the
    // tray menu already use. player.ts has a single listener on that event
    // name, so this is the only wiring needed for the widget's transport
    // buttons to reach real playback.
    static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

    // Widget instance ids Windows has told us are live (via CreateWidget),
    // so a future UpdateWidget push knows which instances to target.
    // Populated/drained by the IWidgetProvider callbacks below.
    static ACTIVE_WIDGETS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

    fn active_widgets() -> &'static Mutex<HashSet<String>> {
        ACTIVE_WIDGETS.get_or_init(|| Mutex::new(HashSet::new()))
    }

    #[derive(Clone, Default)]
    pub struct NowPlaying {
        pub title: Option<String>,
        pub artist: Option<String>,
        pub is_playing: bool,
        // Data URI (e.g. "data:image/jpeg;base64,...") or a reachable URL for
        // the current track's cover art. The now-playing.json template falls
        // back to a themed music-note icon when this is None/empty -- see
        // the nested if(cover, cover, ...) expression on the Image url.
        pub cover: Option<String>,
    }

    pub fn set_now_playing(np: NowPlaying) {
        let cell = NOW_PLAYING.get_or_init(|| Mutex::new(NowPlaying::default()));
        if let Ok(mut guard) = cell.lock() {
            *guard = np;
        }
        push_now_playing_to_all();
    }

    // The Adaptive Card template for the now-playing widget. Deliberately
    // minimal/unstyled starter content -- Data bindings (${title}, ${artist},
    // ${isPlaying}) are wired to push_now_playing_to's payload below; the
    // visual design itself is a follow-up, not something verifiable without
    // an actual Widgets Board to render it in.
    const NOW_PLAYING_TEMPLATE: &str = include_str!("../../assets/widgets/now-playing.json");

    fn push_now_playing_to(widget_id: &str) {
        let np = NOW_PLAYING
            .get_or_init(|| Mutex::new(NowPlaying::default()))
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        let data = serde_json::json!({
            "title": np.title.clone().unwrap_or_default(),
            "artist": np.artist.clone().unwrap_or_default(),
            "isPlaying": np.is_playing,
            "cover": np.cover.clone().unwrap_or_default(),
        })
        .to_string();

        // Sanity-check the template itself parses as JSON before we ever
        // hand it to the host. This can't catch host-specific Adaptive
        // Cards schema issues (unsupported elements, bad $-expressions),
        // but it does catch the class of bug where the embedded file got
        // corrupted/truncated at build time -- which would otherwise fail
        // silently inside UpdateWidget with no useful error.
        if let Err(e) = serde_json::from_str::<serde_json::Value>(NOW_PLAYING_TEMPLATE) {
            log::error!(
                "widget provider: NOW_PLAYING_TEMPLATE is not valid JSON, refusing to push \
                 to {widget_id:?}: {e}"
            );
            return;
        }

        log::debug!(
            "widget provider: pushing to {widget_id:?} -- template_len={} data={}",
            NOW_PLAYING_TEMPLATE.len(),
            data
        );

        let result = (|| -> windows_core::Result<()> {
            let options = WidgetUpdateRequestOptions::CreateInstance(&HSTRING::from(widget_id))
                .inspect_err(|e| {
                    log::error!(
                        "widget provider: WidgetUpdateRequestOptions::CreateInstance failed \
                         for {widget_id:?}: {e:?}"
                    );
                })?;
            options.SetTemplate(&HSTRING::from(NOW_PLAYING_TEMPLATE)).inspect_err(|e| {
                log::error!("widget provider: SetTemplate failed for {widget_id:?}: {e:?}");
            })?;
            options.SetData(&HSTRING::from(data.as_str())).inspect_err(|e| {
                log::error!("widget provider: SetData failed for {widget_id:?}: {e:?}");
            })?;
            let manager = WidgetManager::GetDefault().inspect_err(|e| {
                log::error!("widget provider: WidgetManager::GetDefault failed: {e:?}");
            })?;
            manager.UpdateWidget(&options).inspect_err(|e| {
                log::error!(
                    "widget provider: UpdateWidget failed for {widget_id:?} \
                     (hresult={:?}, message={:?})",
                    e.code(),
                    e.message()
                );
            })?;
            log::info!(
                "widget provider: UpdateWidget succeeded for {widget_id:?} \
                 (title={:?}, has_cover={})",
                np.title,
                np.cover.as_ref().is_some_and(|c| !c.is_empty())
            );
            Ok(())
        })();

        if let Err(e) = result {
            log::warn!("widget provider: failed to push now-playing to {widget_id:?}: {e:?}");
        }
    }

    fn push_now_playing_to_all() {
        let ids: Vec<String> = active_widgets()
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
        for id in ids {
            push_now_playing_to(&id);
        }
    }

    // -------------------------------------------------------------------
    // IWidgetProvider -- the object Windows actually calls into once it's
    // activated our CLSID. Stateless: widget identity always comes in via
    // the method arguments (widget_context.Id() / widget_id), so a single
    // shared instance handles every pinned widget instance.
    // -------------------------------------------------------------------
    #[implement(IWidgetProvider)]
    struct AudionWidgetProvider;

    impl IWidgetProvider_Impl for AudionWidgetProvider_Impl {
        fn CreateWidget(&self, widget_context: Ref<'_, WidgetContext>) -> windows_core::Result<()> {
            let ctx = widget_context.ok()?;
            let id = ctx.Id()?.to_string();
            let definition = ctx.DefinitionId()?.to_string();
            log::info!(
                "widget provider: CreateWidget id={id:?} definition={definition:?}"
            );
            if definition != "AudionNowPlaying" {
                log::warn!(
                    "widget provider: CreateWidget for unexpected definition {definition:?} \
                     (expected \"AudionNowPlaying\" -- check AppxManifest.xml.template's \
                     Definition Id matches)"
                );
            }
            if let Ok(mut widgets) = active_widgets().lock() {
                widgets.insert(id.clone());
            }
            push_now_playing_to(&id);
            Ok(())
        }

        fn DeleteWidget(
            &self,
            widget_id: &HSTRING,
            _custom_state: &HSTRING,
        ) -> windows_core::Result<()> {
            let id = widget_id.to_string();
            log::info!("widget provider: DeleteWidget id={id:?}");
            if let Ok(mut widgets) = active_widgets().lock() {
                widgets.remove(&id);
            }
            Ok(())
        }

        fn OnActionInvoked(
            &self,
            action_invoked_args: Ref<'_, WidgetActionInvokedArgs>,
        ) -> windows_core::Result<()> {
            let args = action_invoked_args.ok()?;
            let verb = args.Verb()?.to_string();
            let data = args.Data()?.to_string();
            let custom_state = args.CustomState()?.to_string();
            log::info!(
                "widget provider: OnActionInvoked verb={verb:?} data={data:?} custom_state={custom_state:?}"
            );

            // Map the card's verb (see assets/widgets/now-playing.json
            // selectAction blocks) onto the same "smtc://event" payload
            // shape that souvlaki's MediaControlEvent and the tray menu
            // already emit. player.ts has one listener for that event name
            // and doesn't care which of the three originated it.
            let event_type = match verb.as_str() {
                "audion.previous" => Some("Previous"),
                "audion.playPause" => Some("Toggle"),
                "audion.next" => Some("Next"),
                other => {
                    log::warn!("widget provider: unrecognized action verb {other:?}");
                    None
                }
            };

            if let Some(event_type) = event_type {
                match APP_HANDLE.get() {
                    Some(app) => {
                        // Always stash first, same as handle_deep_link_url does
                        // for jump list launches: if this OnActionInvoked is
                        // what's cold-starting the app (COM activation
                        // launched the exe because it wasn't running), the
                        // frontend's smtc://event listener isn't attached
                        // yet and this emit is silently dropped. Stashing
                        // means player.ts can still pick it up on its own
                        // startup via get_pending_widget_action, same as
                        // get_pending_play_track for jump list cold starts.
                        if let Some(pending) = app.try_state::<crate::PendingWidgetAction>() {
                            if let Ok(mut guard) = pending.0.lock() {
                                *guard = Some(event_type.to_string());
                            }
                        }
                        if let Err(e) = app.emit(
                            "smtc://event",
                            serde_json::json!({ "type": event_type }),
                        ) {
                            log::warn!("widget provider: failed to emit {event_type}: {e:?}");
                        }
                    }
                    None => {
                        log::warn!(
                            "widget provider: OnActionInvoked fired before AppHandle was bound; \
                             dropping {event_type} action"
                        );
                    }
                }
            }

            Ok(())
        }

        fn OnWidgetContextChanged(
            &self,
            context_changed_args: Ref<'_, WidgetContextChangedArgs>,
        ) -> windows_core::Result<()> {
            let args = context_changed_args.ok()?;
            let ctx = args.WidgetContext()?;
            log::debug!(
                "widget provider: OnWidgetContextChanged id={:?}",
                ctx.Id()?.to_string()
            );
            Ok(())
        }

        fn Activate(&self, widget_context: Ref<'_, WidgetContext>) -> windows_core::Result<()> {
            let ctx = widget_context.ok()?;
            let id = ctx.Id()?.to_string();
            log::info!("widget provider: Activate id={id:?}");
            push_now_playing_to(&id);
            Ok(())
        }

        fn Deactivate(&self, widget_id: &HSTRING) -> windows_core::Result<()> {
            log::info!("widget provider: Deactivate id={:?}", widget_id.to_string());
            Ok(())
        }
    }

    // -------------------------------------------------------------------
    // IClassFactory -- what CoRegisterClassObject actually vends. Windows
    // calls CreateInstance on this to get an IWidgetProvider each time it
    // needs one (once per activation, not once per widget instance).
    // -------------------------------------------------------------------
    #[implement(IClassFactory)]
    struct WidgetProviderFactory;

    impl IClassFactory_Impl for WidgetProviderFactory_Impl {
        fn CreateInstance(
            &self,
            outer: Ref<'_, windows_core::IUnknown>,
            riid: *const GUID,
            object: *mut *mut core::ffi::c_void,
        ) -> windows_core::Result<()> {
            if !outer.is_null() {
                // We don't support COM aggregation -- no legitimate caller
                // needs it for a Widgets Board provider.
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let provider: IWidgetProvider = AudionWidgetProvider.into();
            unsafe { provider.query(riid, object) }.ok()
        }

        fn LockServer(&self, _lock: BOOL) -> windows_core::Result<()> {
            Ok(())
        }
    }

    pub fn set_enabled(app: &AppHandle, enabled: bool) -> Result<(), String> {
        let state = app
            .try_state::<WidgetProviderState>()
            .ok_or_else(|| "WidgetProviderState not managed".to_string())?;

        let mut worker_guard = state
            .worker
            .lock()
            .map_err(|_| "widget provider worker lock poisoned".to_string())?;

        match (enabled, worker_guard.is_some()) {
            (true, false) => {
                let (shutdown_tx, shutdown_rx) = mpsc::channel();
                let (ready_tx, ready_rx) = mpsc::channel();
                let join = std::thread::Builder::new()
                    .name("audion-widget-provider".into())
                    .spawn(move || provider_thread_main(shutdown_rx, ready_tx))
                    .map_err(|e| format!("failed to spawn widget provider thread: {e}"))?;

                // Wait for the thread to actually finish COM registration
                // (or fail) before reporting success back to the frontend.
                // Without this handshake, a CoInitializeEx or
                // CoRegisterClassObject failure would only ever show up in
                // a log line -- the toggle would report "enabled" for a
                // provider that never actually registered.
                match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(Ok(thread_id)) => {
                        *worker_guard = Some(WorkerHandle {
                            shutdown_tx,
                            join,
                            thread_id,
                        });
                        state.enabled.store(true, Ordering::SeqCst);
                        log::info!("widget provider: enabled");
                    }
                    Ok(Err(e)) => {
                        let _ = join.join();
                        return Err(format!("widget provider failed to start: {e}"));
                    }
                    Err(_) => {
                        // Thread is stuck (unlikely -- CoInitializeEx/
                        // CoRegisterClassObject don't block on external
                        // input) or died without signaling. Don't hang the
                        // command forever; surface it instead. The thread
                        // itself is intentionally not joined/killed here --
                        // if it does eventually finish, it'll just be an
                        // orphaned, unregistered thread with nothing
                        // referencing it.
                        return Err("widget provider did not respond within 5s".to_string());
                    }
                }
            }
            (false, true) => {
                if let Some(worker) = worker_guard.take() {
                    // WM_QUIT is the real shutdown signal -- it's what
                    // actually wakes a blocked GetMessageW call.
                    unsafe {
                        let _ = PostThreadMessageW(
                            worker.thread_id,
                            WM_QUIT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    // Belt-and-suspenders: also signal the channel, in case
                    // the pump loop is between GetMessageW calls checking
                    // shutdown_rx rather than blocked inside one.
                    let _ = worker.shutdown_tx.send(());
                    let _ = worker.join.join();
                }
                state.enabled.store(false, Ordering::SeqCst);
                log::info!("widget provider: disabled");
            }
            _ => { /* already in the requested state, no-op */ }
        }

        Ok(())
    }

    fn provider_thread_main(shutdown_rx: mpsc::Receiver<()>, ready_tx: mpsc::Sender<Result<u32, String>>) {
        // SAFETY: this thread lives entirely inside provider_thread_main;
        // CoUninitialize is paired at the end of every return path below.
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
            let msg = format!("CoInitializeEx failed: {e:?}");
            log::error!("widget provider: {msg}");
            let _ = ready_tx.send(Err(msg));
            return;
        }

        let clsid = match GUID::try_from(WIDGET_PROVIDER_CLSID) {
            Ok(g) => g,
            Err(e) => {
                let msg = format!("invalid CLSID constant {WIDGET_PROVIDER_CLSID:?}: {e:?}");
                log::error!("widget provider: {msg}");
                let _ = ready_tx.send(Err(msg));
                unsafe { CoUninitialize() };
                return;
            }
        };

        let factory: IClassFactory = WidgetProviderFactory.into();
        let cookie = match unsafe {
            CoRegisterClassObject(&clsid, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)
        } {
            Ok(cookie) => cookie,
            Err(e) => {
                let msg = format!("CoRegisterClassObject failed: {e:?}");
                log::error!("widget provider: {msg}");
                let _ = ready_tx.send(Err(msg));
                unsafe { CoUninitialize() };
                return;
            }
        };

        let thread_id = unsafe { GetCurrentThreadId() };
        log::info!("widget provider: registered (cookie={cookie}, thread_id={thread_id})");
        // If the receiving end is already gone (set_enabled timed out and
        // moved on), this send just fails silently -- the pump below still
        // runs and stays correctly registered until explicitly disabled.
        let _ = ready_tx.send(Ok(thread_id));

        // Message pump: services COM activation on this STA. The normal
        // exit path is WM_QUIT, posted by set_enabled's disable branch via
        // PostThreadMessageW(thread_id, ...) above. The shutdown_rx check
        // is a secondary path only reachable between messages, kept for
        // defensiveness -- see the comment on WorkerHandle for why WM_QUIT
        // has to be the primary mechanism.
        let mut msg = MSG::default();
        loop {
            if shutdown_rx.try_recv().is_ok() {
                break;
            }
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                // 0 == WM_QUIT, -1 == error; either way, stop pumping.
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if let Err(e) = unsafe { CoRevokeClassObject(cookie) } {
            log::warn!("widget provider: CoRevokeClassObject failed: {e:?}");
        }
        unsafe { CoUninitialize() };
        log::info!("widget provider: pump exited, unregistered");
    }

    // Called once at startup (see lib.rs setup()) so the module has a way
    // to receive now-playing updates without importing the whole app state
    // machine into this file.
    pub fn init(app: &AppHandle) {
        // Bind once. If init() is ever called more than once (it isn't
        // today, but set_or_init cheaply guards against it) the first
        // handle wins -- AppHandle is stable/clonable for the process
        // lifetime so a stale second call is harmless to ignore.
        let _ = APP_HANDLE.set(app.clone());
    }
}

#[cfg(not(target_os = "windows"))]
mod other_os_impl {
    use tauri::AppHandle;

    pub struct WidgetProviderState;

    impl WidgetProviderState {
        pub fn uninitialized() -> Self {
            Self
        }

        pub fn is_enabled(&self) -> bool {
            false
        }
    }

    pub fn set_enabled(_app: &AppHandle, _enabled: bool) -> Result<(), String> {
        Err("Widgets Board is Windows-only".to_string())
    }

    pub fn init(_app: &AppHandle) {}
}

#[cfg(target_os = "windows")]
pub use windows_impl::*;
#[cfg(not(target_os = "windows"))]
pub use other_os_impl::*;

// =============================================================================
// Tauri commands -- thin wrappers, same shape as smtc_set_* commands
// =============================================================================

#[tauri::command]
pub fn widget_set_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    set_enabled(&app, enabled)?;

    // persist so the setting survives restart (lib.rs setup() reads this
    // back to decide whether to auto-start the provider)
    let mut settings = crate::commands::app_settings::load_app_settings(&app);
    settings.widget_enabled = enabled;
    crate::commands::app_settings::save_app_settings(&app, &settings)
}

#[tauri::command]
pub fn widget_get_status(app: AppHandle) -> bool {
    app.try_state::<WidgetProviderState>()
        .map(|s| s.is_enabled())
        .unwrap_or(false)
}