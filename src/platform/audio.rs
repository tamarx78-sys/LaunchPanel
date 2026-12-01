//! オーディオ出力 (再生デバイス) の一覧・既定の出力先の取得と切り替え・変更の通知。
//!
//! 一覧と通知は Windows Core Audio (MMDevice API) の公開 API を使う。既定の出力先を変える公開 API は
//! ないため、切り替えだけは非公開の IPolicyConfig (Windows 7 以降、Windows 10/11 でも同じ
//! インターフェース。EarTrumpet や SoundSwitch など多くのツールが使っている) を使う。Windows の更新で
//! 使えなくなる可能性があるので、失敗しても落とさず false を返し、表示は実際の既定の出力先を
//! 読み直して合わせる。

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eCommunications,
    eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{PCWSTR, PWSTR, implement};

use crate::platform::wide::to_wide;

/// 再生デバイス。
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// 固有 ID (接続し直しても変わらない)
    pub id: String,
    /// Windows の表示名 (例: 「スピーカー (Realtek(R) Audio)」)
    pub name: String,
}

/// 表示名を短くする (末尾の「(製品名)」を除く。除くと空になる時はそのまま)。
pub fn short_name(name: &str) -> String {
    let trimmed = name.trim();
    match trimmed.find(" (") {
        Some(i) if i > 0 => trimmed[..i].trim().to_owned(),
        _ => trimmed.to_owned(),
    }
}

fn enumerator() -> Option<IMMDeviceEnumerator> {
    // SAFETY: COM オブジェクトの生成 (UI スレッドは OleInitialize 済み)
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

/// 接続中の再生デバイスの一覧。
pub fn outputs() -> Vec<Output> {
    let Some(e) = enumerator() else {
        return Vec::new();
    };
    // SAFETY: デバイスの列挙と参照のみ
    unsafe {
        let Ok(list) = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let count = list.GetCount().unwrap_or(0);
        (0..count)
            .filter_map(|i| list.Item(i).ok())
            .filter_map(|d| {
                Some(Output {
                    id: device_id(&d)?,
                    name: friendly_name(&d).unwrap_or_default(),
                })
            })
            .collect()
    }
}

/// # Safety
/// `d` は有効なデバイス。
unsafe fn device_id(d: &IMMDevice) -> Option<String> {
    // SAFETY: 返された文字列は CoTaskMemFree で解放する
    unsafe {
        let p = d.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// # Safety
/// `d` は有効なデバイス。
unsafe fn friendly_name(d: &IMMDevice) -> Option<String> {
    // SAFETY: プロパティの読み取り。返された文字列は CoTaskMemFree で解放する
    unsafe {
        let store = d.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let p: PWSTR = PropVariantToStringAlloc(&value).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// 既定の出力先の監視と切り替え。変更 (既定の出力先・接続状態) のたびに `message` を
/// `hwnd` へ送る。捨てると通知の登録を外す。
pub struct Audio {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl Audio {
    pub fn new(hwnd: HWND, message: u32) -> Option<Self> {
        let enumerator = enumerator()?;
        let client: IMMNotificationClient = Notifier {
            hwnd: hwnd.0 as isize,
            message,
        }
        .into();
        // SAFETY: 通知の登録 (Drop で外す)
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.ok()?;
        Some(Self { enumerator, client })
    }

    /// 既定の出力先 (通常の役割) の ID。
    pub fn default_output(&self) -> Option<String> {
        // SAFETY: 参照のみ
        unsafe {
            let d = self
                .enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()?;
            device_id(&d)
        }
    }

    /// `id` のデバイスの Windows の表示名 (接続されていなくても登録済みなら取れる)。
    pub fn name_of(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        let wide = to_wide(id);
        // SAFETY: 参照のみ (文字列は呼び出し中有効)
        unsafe {
            let d = self.enumerator.GetDevice(PCWSTR(wide.as_ptr())).ok()?;
            friendly_name(&d)
        }
    }

    /// `id` のデバイスが接続されていて使えるか。
    pub fn is_available(&self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        let wide = to_wide(id);
        // SAFETY: 参照のみ (文字列は呼び出し中有効)
        unsafe {
            self.enumerator
                .GetDevice(PCWSTR(wide.as_ptr()))
                .and_then(|d| d.GetState())
                .is_ok_and(|s| s == DEVICE_STATE_ACTIVE)
        }
    }

    /// `id` を既定の出力先にする (通常・マルチメディア・通信のすべての役割)。
    pub fn set_default(&self, id: &str) -> bool {
        let wide = to_wide(id);
        // SAFETY: 非公開インターフェースの呼び出し (文字列は呼び出し中有効)
        unsafe {
            let Ok(policy) =
                CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
            else {
                crate::log::write("出力先の切り替えに使う IPolicyConfig を作れません");
                return false;
            };
            let mut ok = true;
            for role in [eConsole, eMultimedia, eCommunications] {
                let hr = set_default_endpoint(&policy, PCWSTR(wide.as_ptr()), role);
                if hr.is_err() {
                    crate::log::write(&format!("出力先を切り替えられません: {hr:?}"));
                    ok = false;
                }
            }
            ok
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // SAFETY: new で登録した通知を外す
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}

/// Core Audio からの変更通知 (オーディオサービスのスレッドから呼ばれる)。UI スレッドへ知らせるだけ。
#[implement(IMMNotificationClient)]
struct Notifier {
    hwnd: isize,
    message: u32,
}

impl Notifier {
    fn notify(&self) {
        // SAFETY: メッセージの送信のみ
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                self.message,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

impl IMMNotificationClient_Impl for Notifier_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        self.notify();
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.notify();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.notify();
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender && role == eConsole {
            self.notify();
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        // 音量などで頻繁に来るので無視する
        Ok(())
    }
}

// ───────────── 非公開の IPolicyConfig ─────────────

// COM の宣言どおりのメソッド名にするので、名前の規則の警告をこのモジュールだけ外す
#[allow(non_snake_case)]
mod policy {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::ERole;
    use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR, interface};

    /// CPolicyConfigClient
    pub const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    /// 既定の出力先を変えるための非公開インターフェース。使うのは SetDefaultEndpoint だけだが、
    /// 仮想関数表の位置を合わせるため、前にあるメソッドも順に宣言する (引数は使わないので簡略)。
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self, id: PCWSTR, format: *mut *mut core::ffi::c_void) -> HRESULT;
        fn GetDeviceFormat(
            &self,
            id: PCWSTR,
            default: i32,
            format: *mut *mut core::ffi::c_void,
        ) -> HRESULT;
        fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
        fn SetDeviceFormat(
            &self,
            id: PCWSTR,
            endpoint: *mut core::ffi::c_void,
            mix: *mut core::ffi::c_void,
        ) -> HRESULT;
        fn GetProcessingPeriod(
            &self,
            id: PCWSTR,
            default: i32,
            period: *mut i64,
            minimum: *mut i64,
        ) -> HRESULT;
        fn SetProcessingPeriod(&self, id: PCWSTR, period: *mut i64) -> HRESULT;
        fn GetShareMode(&self, id: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn SetShareMode(&self, id: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn GetPropertyValue(
            &self,
            id: PCWSTR,
            key: *const PROPERTYKEY,
            value: *mut core::ffi::c_void,
        ) -> HRESULT;
        fn SetPropertyValue(
            &self,
            id: PCWSTR,
            key: *const PROPERTYKEY,
            value: *mut core::ffi::c_void,
        ) -> HRESULT;
        fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
    }

    /// 宣言したメソッドはこのモジュールの外から呼べないので、ここで包む。
    ///
    /// # Safety
    /// `id` は呼び出し中有効な NUL 終端の文字列。
    pub unsafe fn set_default_endpoint(p: &IPolicyConfig, id: PCWSTR, role: ERole) -> HRESULT {
        // SAFETY: 呼び出し側の保証どおり
        unsafe { p.SetDefaultEndpoint(id, role) }
    }
}

use policy::{CLSID_POLICY_CONFIG, IPolicyConfig, set_default_endpoint};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        assert_eq!(short_name("スピーカー (Realtek(R) Audio)"), "スピーカー");
        assert_eq!(short_name("Headphones (USB DAC)"), "Headphones");
        assert_eq!(short_name("(Unknown)"), "(Unknown)");
        assert_eq!(short_name("  HDMI  "), "HDMI");
    }
}
