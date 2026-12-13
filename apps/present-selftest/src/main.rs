//! Presents at a known rate with a timed pause, for checking the capture tools
//! without the title (ops OPS-004 part 2).
//!
//! A borderless window covers the primary monitor. In `native` mode its D3D12
//! flip-model swap chain is the monitor's size; in `scaled` mode it is 3840x2160,
//! stretched down, the composed path the title takes on a 1440p monitor. After a
//! lead-in with no presents (so the capture is attached), it clears and presents
//! at `--fps` for `--run-s`, presents nothing for `--pause-s`, presents for
//! `--run-s` again, waits `--tail-s` and exits. Its report (`--out`, JSON) holds
//! its own count of presents and the times around the pause, for the check in
//! `ops\tools\recorder_selftest.py` to hold PresentMon's rows against.
//!
//! The picture is a dark colour that drifts over seconds: nothing flashes.
//! Esc or closing the window ends it early, and the report says so.

mod plan;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use plan::{Phase, Plan, Report};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_FENCE_FLAG_NONE,
    D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
    D3D12_RESOURCE_BARRIER_FLAG_NONE, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_STATE_PRESENT,
    D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER,
    D3D12CreateDevice, ID3D12CommandAllocator, ID3D12CommandQueue, ID3D12DescriptorHeap, ID3D12Device,
    ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactory2,
    IDXGISwapChain3,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW, LoadCursorW, MSG, PM_REMOVE,
    PeekMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow, TranslateMessage, WM_CLOSE, WM_DESTROY,
    WM_KEYDOWN, WNDCLASSEXW, WS_EX_APPWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{Interface, Result, w};

const BUFFERS: u32 = 3;
const VK_ESCAPE: usize = 0x1B;

static CLOSED: AtomicBool = AtomicBool::new(false);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let plan = match Plan::parse(&args) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("present-selftest: {e}\nusage: {}", plan::USAGE);
            std::process::exit(2);
        }
    };
    let mut report = Report { mode: plan.mode.name().to_owned(), fps: plan.fps, ..Default::default() };
    let result = run(&plan, &mut report);
    if let Err(e) = &result {
        report.error = Some(format!("{e}"));
    }
    if let Err(e) = std::fs::write(&plan.out, report.to_json()) {
        eprintln!("present-selftest: cannot write {}: {e}", plan.out);
        std::process::exit(3);
    }
    print!("{}", report.to_json());
    std::process::exit(if report.error.is_none() && report.present_errors == 0 { 0 } else { 1 });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 == VK_ESCAPE => {
            // SAFETY: our own window, on its own thread.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: as above.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            CLOSED.store(true, Ordering::Relaxed);
            // SAFETY: plain call on the window's thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: the default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The primary monitor's rectangle in its own pixels: (left, top, width, height).
fn primary_monitor() -> (i32, i32, u32, u32) {
    // SAFETY: plain queries.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut mi);
        let r = mi.rcMonitor;
        (r.left, r.top, (r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
    }
}

fn make_window(rect: (i32, i32, u32, u32)) -> Result<HWND> {
    // SAFETY: window class registration and creation for this process.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("DarpPresentSelftest");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class,
            w!("Darp present self-test"),
            WS_POPUP | WS_VISIBLE,
            rect.0,
            rect.1,
            rect.2 as i32,
            rect.3 as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = SetForegroundWindow(hwnd);
        Ok(hwnd)
    }
}

/// Handles waiting messages; false once the window is gone.
fn pump() -> bool {
    let mut msg = MSG::default();
    // SAFETY: the message loop of this thread.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    !CLOSED.load(Ordering::Relaxed)
}

fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it (as larp-gpu's host.rs).
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

struct Gpu {
    queue: ID3D12CommandQueue,
    swap_chain: IDXGISwapChain3,
    targets: Vec<ID3D12Resource>,
    rtv: Vec<D3D12_CPU_DESCRIPTOR_HANDLE>,
    allocators: Vec<ID3D12CommandAllocator>,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    fence_values: Vec<u64>,
    next_value: u64,
    event: HANDLE,
    _heap: ID3D12DescriptorHeap,
}

impl Gpu {
    fn new(hwnd: HWND, size: (u32, u32)) -> Result<Gpu> {
        // SAFETY: plain object creation for our own window.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device)?;
            let device = device.ok_or_else(windows::core::Error::empty)?;
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0,
                Height: size.1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: BUFFERS,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let swap_chain = factory.CreateSwapChainForHwnd(&queue, hwnd, &desc, None, None)?.cast::<IDXGISwapChain3>()?;
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: BUFFERS,
                ..Default::default()
            })?;
            let start = heap.GetCPUDescriptorHandleForHeapStart();
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
            let mut targets = Vec::new();
            let mut rtv = Vec::new();
            let mut allocators = Vec::new();
            for i in 0..BUFFERS {
                let target: ID3D12Resource = swap_chain.GetBuffer(i)?;
                let handle = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + i as usize * step };
                device.CreateRenderTargetView(&target, None, handle);
                targets.push(target);
                rtv.push(handle);
                allocators.push(device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT)?);
            }
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocators[0], None)?;
            list.Close()?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = CreateEventW(None, false, false, None)?;
            Ok(Gpu {
                queue,
                swap_chain,
                targets,
                rtv,
                allocators,
                list,
                fence,
                fence_values: vec![0; BUFFERS as usize],
                next_value: 1,
                event,
                _heap: heap,
            })
        }
    }

    fn wait_for(&self, value: u64) -> Result<()> {
        // SAFETY: our fence and event.
        unsafe {
            if value != 0 && self.fence.GetCompletedValue() < value {
                self.fence.SetEventOnCompletion(value, self.event)?;
                WaitForSingleObject(self.event, INFINITE);
            }
        }
        Ok(())
    }

    /// Clears the back buffer to `colour` and presents it. Err only for a failed
    /// recording; a failed Present comes back as Ok(false).
    fn frame(&mut self, colour: [f32; 4]) -> Result<bool> {
        // SAFETY: recording and submission on our own queue; the buffer's
        // previous use is waited for first.
        unsafe {
            let i = self.swap_chain.GetCurrentBackBufferIndex() as usize;
            self.wait_for(self.fence_values[i])?;
            self.allocators[i].Reset()?;
            self.list.Reset(&self.allocators[i], None)?;
            self.list.ResourceBarrier(&[transition(&self.targets[i], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            self.list.ClearRenderTargetView(self.rtv[i], &colour, None);
            self.list.ResourceBarrier(&[transition(&self.targets[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            let presented = self.swap_chain.Present(0, DXGI_PRESENT(0)).is_ok();
            self.queue.Signal(&self.fence, self.next_value)?;
            self.fence_values[i] = self.next_value;
            self.next_value += 1;
            Ok(presented)
        }
    }

    fn idle(&mut self) -> Result<()> {
        // SAFETY: our queue and fence.
        unsafe { self.queue.Signal(&self.fence, self.next_value)? };
        self.wait_for(self.next_value)?;
        self.next_value += 1;
        Ok(())
    }
}

/// A dark colour that drifts slowly (a full turn in about 20 s): nothing flashes.
fn colour(since: Duration) -> [f32; 4] {
    let t = since.as_secs_f32() * 0.3;
    [0.12 + 0.08 * t.sin(), 0.12 + 0.08 * (t + 2.1).sin(), 0.16 + 0.08 * (t + 4.2).sin(), 1.0]
}

fn run(plan: &Plan, report: &mut Report) -> Result<()> {
    // SAFETY: a process-wide setting made before any window exists.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let rect = primary_monitor();
    report.monitor = (rect.2, rect.3);
    report.swap_chain = plan.mode.swap_chain(report.monitor);
    let hwnd = make_window(rect)?;
    let mut gpu = Gpu::new(hwnd, report.swap_chain)?;

    let shown = Instant::now();
    let period = plan.period();
    let mut phase = Phase::Lead;
    let mut count_in_phase: u32 = 0;
    loop {
        if !pump() {
            gpu.idle()?;
            return Err(windows::core::Error::new(windows::core::HRESULT(1), "the window was closed before the plan ended"));
        }
        let since = shown.elapsed();
        let now_phase = plan.phase(since);
        if now_phase != phase {
            phase = now_phase;
            count_in_phase = 0;
        }
        if phase == Phase::Done {
            break;
        }
        if !phase.presents() {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        // The next frame's moment in this phase; frames are counted from the phase's start.
        let due = plan.phase_start(phase) + period * count_in_phase;
        if due > since {
            std::thread::sleep(due - since);
            continue;
        }
        let ok = gpu.frame(colour(since))?;
        let at = SystemTime::now();
        count_in_phase += 1;
        if !ok {
            report.present_errors += 1;
            continue;
        }
        report.first_present.get_or_insert(at);
        report.last_present = Some(at);
        match phase {
            Phase::Before => {
                report.presents_before += 1;
                report.pause_from = Some(at);
            }
            Phase::After => {
                report.presents_after += 1;
                report.pause_to.get_or_insert(at);
            }
            _ => {}
        }
    }
    gpu.idle()?;
    // SAFETY: our own window.
    let _ = unsafe { DestroyWindow(hwnd) };
    pump();
    Ok(())
}
