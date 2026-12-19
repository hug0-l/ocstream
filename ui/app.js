/* OpenCapture Stream — control room behaviour (aligned SPA shell).
 * Vanilla JS, same-origin fetch only. No external requests, no frameworks.
 * All dynamic values are rendered with DOM nodes / textContent, never raw HTML strings.
 */
(() => {
  'use strict';

  const REFRESH_MS = 1500;
  const FETCH_TIMEOUT_MS = 4500;
  const DEMO_USERNAME = 'admin';
  const SESSION_KEY = 'ocstream.demo.session';
  const PERSIST_SESSION_KEY = 'ocstream.demo.session.persist';
  const SESSION_TTL_MS = 8 * 60 * 60 * 1000;
  const REMEMBER_KEY = 'ocstream.demo.remember';
  const ADMIN_USER_ID = '00000000-0000-4000-8000-00000000000a';
  const SIGNIN_HASH = '#/signin';
  const HOME_HASH = '#/live/sources';

  const ROUTES = {
    sources: '/live/sources',
    programs: '/live/programs',
    encoders: '/live/encoders',
    packages: '/live/packages',
    channels: '/live/channels',
    workers: '/live/workers',
    snmp: '/live/snmp',
  };
  const SCREEN_TITLES = {
    sources: 'Sources',
    programs: 'Programs',
    encoders: 'Encoders',
    packages: 'Packages',
    channels: 'Channels',
    workers: 'Workers',
    snmp: 'SNMP',
  };
  const LANG_KEY = 'ocstream.lang';
  const LANG_DEFAULT = 'en';
  const SUPPORTED_LANGS = ['en', 'zh-Hant'];

  /* English -> Traditional Chinese (zh-Hant) dictionary for major UI labels
   * and every new dialog. The selector stores the choice in localStorage. */
  const I18N = {
    'zh-Hant': {
      'Workspace': '工作區',
      'Diagnostics': '診斷',
      'Sources': '訊號來源',
      'Programs': '節目',
      'Encoders': '編碼器',
      'Packages': '封裝',
      'Channels': '頻道',
      'Workers': '工作程序',
      'Protocol Console': '協定主控台',
      'Sign In': '登入',
      'Username': '使用者名稱',
      'Password': '密碼',
      'Remember Me': '記住我',
      'Change Password': '變更密碼',
      'Log Out': '登出',
      'Export Configuration': '匯出設定',
      'Import Configuration': '匯入設定',
      'Upload Assets': '上傳素材',
      'Upload Asset': '上傳素材',
      'Settings': '設定',
      'Download System Logs': '下載系統日誌',
      'About': '關於',
      'Account': '帳戶',
      'System menu': '系統選單',
      'Live workers': '執行中工作程序',
      'Language': '語言',
      'Sources': '訊號來源',
      'Programs': '節目',
      'Encoders': '編碼器',
      'Packages': '封裝',
      'Channels': '頻道',
      'Program detail': '節目詳細資料',
      'Program structure': '節目結構',
      'Configure Program': '設定節目',
      'Add Program': '新增節目',
      'Save Program': '儲存節目',
      'Copy Program': '複製節目',
      'Remove Program': '移除節目',
      'Edit Program': '編輯節目',
      'Add Rendition': '新增轉譯',
      'Edit Rendition': '編輯轉譯',
      'Configure Rendition': '設定轉譯',
      'Configure Segment': '設定片段',
      'Edit Segment': '編輯片段',
      'Configure Material': '設定素材層',
      'Edit Material': '編輯素材層',
      'Trigger Conditions': '觸發條件',
      'Resource Browser': '資源瀏覽器',
      'Make this segment active.': '將此片段設為作用中。',
      'Remove Segment': '移除片段',
      'Segment detail': '片段詳細資料',
      'Segment layers': '片段圖層',
      'Materials': '素材層',
      'Guides': '輔助線',
      'Labels': '標籤',
      'Name': '名稱',
      'Description': '說明',
      'Renditions': '轉譯',
      'Rendition': '轉譯',
      'Kind': '類型',
      'Resource': '資源',
      'Label': '標籤',
      'X (%)': 'X (%)',
      'Y (%)': 'Y (%)',
      'Width (%)': '寬度 (%)',
      'Height (%)': '高度 (%)',
      'Opacity (0–1)': '不透明度 (0–1)',
      'Z-order': 'Z 順序',
      'Image': '圖片',
      'Video': '視訊',
      'Audio': '音訊',
      'Text': '文字',
      'Color': '色彩',
      'Audio Tracks': '音訊軌',
      'Track name': '軌道名稱',
      'Language': '語言',
      'Audio channels': '聲道數',
      'Append': '附加',
      'Add audio track': '新增音軌',
      '+ Add audio track': '+ 新增音軌',
      'Start': '開始',
      'End': '結束',
      'Start type': '開始類型',
      'Start value': '開始值',
      'Start offset (ms)': '開始位移 (ms)',
      'End type': '結束類型',
      'End value': '結束值',
      'End offset (ms)': '結束位移 (ms)',
      'Encoders': '編碼器',
      'Encoder detail': '編碼器詳細資料',
      'Configure Encoder': '設定編碼器',
      'Edit Encoder': '編輯編碼器',
      'Copy Encoder': '複製編碼器',
      'Remove Encoder': '移除編碼器',
      'Add a new encoder.': '新增編碼器。',
      'Streams': '串流',
      'Stream': '串流',
      'Add a new stream.': '新增串流。',
      'Custom Stream': '自訂串流',
      'All Presets': '所有預設',
      'Add from preset': '從預設新增',
      'Configure Stream': '設定串流',
      'Edit Stream': '編輯串流',
      'Target': '目標',
      'Actions': '操作',
      'Video codec': '視訊編碼器',
      'Profile': '設定檔',
      'Width': '寬度',
      'Height': '高度',
      'Framerate (fps)': '畫面更新率 (fps)',
      'Video bitrate (kbps)': '視訊位元率 (kbps)',
      'Rate control': '速率控制',
      'Keyframe interval (frames)': '關鍵畫面間隔 (影格)',
      'Audio codec': '音訊編碼器',
      'Audio bitrate (kbps)': '音訊位元率 (kbps)',
      'Sample rate (Hz)': '取樣率 (Hz)',
      'AAC': 'AAC',
      'None (audio only)': '無（僅音訊）',
      'None (video only)': '無（僅視訊）',
      'Packages': '封裝',
      'Package detail': '封裝詳細資料',
      'Package configuration': '封裝設定',
      'Materialization status': '產出狀態',
      'Add a new package.': '新增封裝。',
      'Add a new variant.': '新增變體。',
      'Preview Package': '預覽封裝',
      'Edit Package': '編輯封裝',
      'Configure Package': '設定封裝',
      'Copy Package': '複製封裝',
      'Remove Package': '移除封裝',
      'Materialize': '產出檔案',
      'Materialize Package': '產出封裝檔案',
      'Refresh status': '重新整理狀態',
      'Refresh Status': '重新整理狀態',
      'Save Package Config': '儲存封裝設定',
      'Reset': '重設',
      'Config (JSON object)': '設定 (JSON 物件)',
      'Variants': '變體',
      'Selected package': '已選封裝',
      'Configure Variant': '設定變體',
      'Edit Variant': '編輯變體',
      'Variant config (JSON object)': '變體設定 (JSON 物件)',
      'Video Stream': '視訊串流',
      'Audio Stream': '音訊串流',
      'Package type': '封裝類型',
      'Channel': '頻道',
      'Preview URL': '預覽 URL',
      'Copy URL': '複製 URL',
      'Open Preview Page': '開啟預覽頁面',
      'Open Artifact': '開啟產出檔案',
      'Offline scan code': '離線掃描碼',
      'Channel detail': '頻道詳細資料',
      'Configure Channel': '設定頻道',
      'Channel Start': '頻道啟動',
      'Captioning': '字幕',
      'Captioning Preview': '字幕預覽',
      'Channel Captioning Preview': '頻道字幕預覽',
      'StartPreview': '開始預覽',
      'Mute': '靜音',
      'Back to Channel': '返回頻道',
      'Copy to clipboard.': '複製到剪貼簿。',
      'Open in new window.': '在新視窗開啟。',
      'Packages / Outputs': '封裝 / 輸出',
      'Outputs': '輸出',
      'Package': '封裝',
      'Add a package.': '新增封裝。',
      'Schedule Channel Activation': '排程頻道啟用',
      'Scheduled Streams': '已排程串流',
      'Configure Channel Event': '設定頻道事件',
      'Event': '事件',
      'Title': '標題',
      'Schedule': '排程',
      'Weekdays': '星期',
      'Once': '一次',
      'Daily': '每日',
      'Weekly': '每週',
      'Monthly': '每月',
      'Sunday': '星期日',
      'Monday': '星期一',
      'Tuesday': '星期二',
      'Wednesday': '星期三',
      'Thursday': '星期四',
      'Friday': '星期五',
      'Saturday': '星期六',
      'Event Time — Start': '事件時間 — 開始',
      'Event Time — End': '事件時間 — 結束',
      'Range — Start By': '範圍 — 開始於',
      'Range — End By': '範圍 — 結束於',
      'Invalid range.': '範圍無效。',
      'Network Configuration': '網路設定',
      'External Resources': '外部資源',
      'Notifications': '通知',
      'Thumbnails': '縮圖',
      'Social Media Accounts': '社群媒體帳號',
      'Audio Descriptions': '音訊描述',
      'Advanced': '進階',
      'General': '一般',
      'Filter': '篩選',
      'All resources': '所有資源',
      'Images': '圖片',
      'Videos': '影片',
      'Text / other': '文字 / 其他',
      'Select Resource': '選取資源',
      'No resource selected': '未選取資源',
      'No resource selected.': '未選取資源。',
      'Cancel': '取消',
      'Save': '儲存',
      'Close': '關閉',
      'Remove': '移除',
      'Edit': '編輯',
      'Copy': '複製',
      'Duplicate': '複製一份',
      'Delete': '刪除',
      'Browse': '瀏覽',
      'Open': '開啟',
      'Add': '新增',
      'No streams yet': '尚無串流',
      'No programs yet': '尚無節目',
      'No encoders yet': '尚無編碼器',
      'No packages yet': '尚無封裝',
      'No variants': '尚無變體',
      'No channels yet': '尚無頻道',
      'No materials yet': '尚無素材層',
      'Status': '狀態',
      'State': '狀態',
      'Loading…': '載入中…',
      'Unmute': '取消靜音',
      'Error correction': '錯誤更正',
      'QR code': 'QR 碼',
      'Standards-compliant QR code generated by the server (POST /api/qr) for the preview URL; no external service is used.': '由伺服器 (POST /api/qr) 依預覽 URL 產生的標準 QR 碼；不使用外部服務。',
      'Standards-compliant QR code for the preview URL': '預覽 URL 的標準 QR 碼',
      'Caption Track': '字幕軌',
      'Import WebVTT / SRT / SCC file': '匯入 WebVTT / SRT / SCC 檔案',
      'SCC (CEA-608)': 'SCC (CEA-608)',
      'Live video preview appears here when the channel has a playable same-origin HLS preview playlist; otherwise captions render on the timeline.': '當頻道有可播放的同源 HLS 預覽播放清單時，即時視訊會顯示於此；否則字幕會顯示在時間軸上。',
      'Caption content (WebVTT, SRT, SCC, inline text or cues JSON)': '字幕內容（WebVTT、SRT、SCC、行內文字或 Cues JSON）',
      'Format': '格式',
      'Auto-detect': '自動偵測',
      'WebVTT': 'WebVTT',
      'SRT': 'SRT',
      'Inline lines': '行內文字',
      'Cues JSON': 'Cues JSON',
      'Caption content (WebVTT, SRT, inline text or cues JSON)': '字幕內容（WebVTT、SRT、行內文字或 Cues JSON）',
      'Save Captions': '儲存字幕',
      'Save caption cues to this channel.': '將字幕提示儲存到這個頻道。',
      'Clear Captions': '清除字幕',
      'Clear stored caption cues.': '清除已儲存的字幕提示。',
      'no captions uploaded': '尚未上傳字幕',
      'materialized': '已產出',
      'not materialized': '尚未產出',
      'variant not materialized': '變體尚未產出',
      'status error': '狀態錯誤',
      'unknown': '未知',
      'previewing': '預覽中',
      'captioning on': '字幕開啟',
      'captioning off': '字幕關閉',
      'captioning enabled': '字幕已啟用',
      'captioning disabled': '字幕已停用',
      'fired': '已觸發',
      'no encoder': '無編碼器',
      'no package': '無封裝',
      'no segment': '無片段',
      'active segment': '作用中片段',
      'inactive': '未作用',
      'idle': '閒置',
      'error': '錯誤',
      'loading': '載入中',
      'error loading preview': '載入預覽失敗',
      'no captions yet': '尚無字幕',
      'Webhooks': 'Webhook 訂閱',
      'Event Webhooks': '事件 Webhook',
      'Outbound signed HTTP(S) event deliveries. Each POST is signed with HMAC-SHA256 (X-OCStream-Signature: sha256=…) using the subscription secret; failed transport, 5xx and 429 responses are retried up to 3 attempts with bounded backoff, other 4xx responses are not retried. Secrets are write-only and never returned by the API.': '對外送出的簽章 HTTP(S) 事件通知。每次 POST 使用訂閱密鑰以 HMAC-SHA256 簽章（標頭 X-OCStream-Signature: sha256=…）；傳輸失敗、5xx 與 429 回應最多重試 3 次並採用有界退避，其他 4xx 回應不重試。密鑰僅可寫入，API 永不回傳。',
      'Endpoint URL': '端點 URL',
      'Signing secret': '簽章密鑰',
      'At least 8 characters': '至少 8 個字元',
      'Leave blank to keep the stored secret': '留空以保留已儲存的密鑰',
      'Enabled': '已啟用',
      'Disabled': '已停用',
      'Events': '事件',
      'All events (*)': '所有事件 (*)',
      'webhook.test (test deliveries only)': 'webhook.test（僅測試遞送）',
      'Save webhook': '儲存 Webhook',
      'Clear form': '清除表單',
      'Subscriptions': '訂閱',
      'No webhooks configured': '尚未設定 Webhook',
      'Add an endpoint URL and signing secret above to receive signed event deliveries.': '在上方新增端點 URL 與簽章密鑰，即可接收簽章事件通知。',
      'Delivery history · bounded 200 entries': '遞送紀錄 · 上限 200 筆',
      'Recent deliveries': '最近遞送',
      'Refresh': '重新整理',
      'Time': '時間',
      'Attempts': '嘗試次數',
      'Detail': '詳細資料',
      'Loading delivery history…': '載入遞送紀錄中…',
      'Test delivery': '測試遞送',
      'delivered': '已送達',
      'failed': '失敗',
      'dropped': '已丟棄',
      'No deliveries yet.': '尚無遞送紀錄。',
      'Name is required.': '名稱為必填。',
      'Endpoint URL must start with http:// or https://.': '端點 URL 必須以 http:// 或 https:// 開頭。',
      'Signing secret must be at least 8 characters.': '簽章密鑰至少需要 8 個字元。',
      'Signing secret must be at least 8 characters (or leave blank to keep the stored secret).': '簽章密鑰至少需要 8 個字元（或留空以保留已儲存的密鑰）。',
      'Select at least one event (or "All events").': '請至少選取一個事件（或「所有事件」）。',
      'Saving…': '儲存中…',
      'Webhook subscriptions': 'Webhook 訂閱',
    },
  };

  /* Regex rewrites for dynamic statuses, pills, tooltips and toast messages
   * (applied after exact dictionary lookup). */
  const DYNAMIC_RULES = {
    'zh-Hant': [
      [/^Saved (\d+) caption cues? for channel #(\d+)\.$/, '已儲存頻道 #$2 的 $1 個字幕提示。'],
      [/^Cleared caption cues? for channel #(\d+)\.$/, '已清除頻道 #$1 的字幕提示。'],
      [/^Caption save failed — (.*)$/, '字幕儲存失敗 — $1'],
      [/^Clear captions failed — (.*)$/, '清除字幕失敗 — $1'],
      [/^Caption preview failed — (.*)$/, '字幕預覽失敗 — $1'],
      [/^Materialize failed — (.*)$/, '產出失敗 — $1'],
      [/^Preview failed: (.*)$/, '預覽失敗：$1'],
      [/^Save failed: (.*)$/, '儲存失敗：$1'],
      [/^Channel #(\d+): (start|stop|complete) (requested…|→ .+|failed.*)$/, '頻道 #$1：$2 $3'],
      [/^Scheduled event #(\d+) (saved|updated)\.$/, '已排程事件 #$1 已$2。'],
      [/^Loaded (.+) Press Save Captions to import it\.$/, '已載入 $1，按「儲存字幕」匯入。'],
      [/^QR code unavailable: (.*)$/, 'QR 碼無法使用：$1'],
      [/^Selected (.+ resource)$/, '已選取 $1'],
      [/^Resource (.+) selected\.$/, '已選取資源 $1。'],
      [/^field '([^']+)' is required$/, '缺少必要欄位「$1」'],
      [/^field '([^']+)' must be (.+)$/, '欄位「$1」必須為 $2'],
      [/^channel (\d+) not found$/, '找不到頻道 $1'],
      [/^encoder (\d+) not found$/, '找不到編碼器 $1'],
      [/^package (\d+) not found$/, '找不到封裝 $1'],
      [/^variant (\d+) not found(.*)$/, '找不到變體 $1$2'],
      [/^program (\d+) not found$/, '找不到節目 $1'],
      [/^stream (\d+) not found(.*)$/, '找不到串流 $1$2'],
      [/^schedule (\d+) not found$/, '找不到排程 $1'],
      [/^request body is empty$/, '請求內容為空'],
      [/^invalid JSON.*$/, 'JSON 格式無效'],
      [/^method not allowed$/, '不允許的方法'],
      [/^not found$/, '找不到資源'],
      [/^validation failed:/i, '驗證失敗：'],
      [/^Clear failed:/, '清除失敗：'],
      [/^Import failed:/, '匯入失敗：'],
      [/^Copy failed/, '複製失敗'],
      [/^Preset (.+)$/, '預設 $1'],
      [/^Variant (.+)$/, '變體 $1'],
      [/^Live · (\d+) programs?$/, '即時 · $1 個節目'],
      [/^Live · (\d+) encoders?$/, '即時 · $1 個編碼器'],
      [/^Live · (\d+) packages?$/, '即時 · $1 個封裝'],
      [/^Live · (\d+) channels?$/, '即時 · $1 個頻道'],
      [/^(\d+) streams?$/, '$1 個串流'],
      [/^(\d+) variants?$/, '$1 個變體'],
      [/^(\d+) encoders?$/, '$1 個編碼器'],
      [/^(\d+) packages?$/, '$1 個封裝'],
      [/^(\d+) programs?$/, '$1 個節目'],
      [/^previewing · (\d+) cues?$/, '預覽中 · $1 個字幕提示'],
      [/^(\d+) stored cues$/, '已儲存 $1 個字幕提示'],
      [/^(\d+)\/(\d+) materialized$/, '已產出 $1/$2'],
      [/^Updated (.+)$/, '更新於 $1'],
      [/^Channel (\d+)$/, '頻道 $1'],
      [/^Channel #(\d+) · (.*)$/, '頻道 #$1 · $2'],
      [/^Channel #(\d+)：/g, '頻道 #$1：'],
      [/^Channel #(\d+) (created in|updated\.|removed\.)/g, '頻道 #$1 已建立於 $2'],
      [/\bsaved\./g, '已儲存。'],
      [/\badded\./g, '已新增。'],
      [/\bupdated\./g, '已更新。'],
      [/\bremoved\./g, '已移除。'],
      [/\bduplicated\./g, '已複製。'],
      [/\bcleared\./g, '已清除。'],
      [/\bcopied to #(\d+)\./g, '已複製為 #$1。'],
      [/\bcopied\./g, '已複製。'],
      [/\bselected\./g, '已選取。'],
      [/\bcreated\b/g, '已建立'],
      [/\bmaterialized\b/g, '已產出'],
      [/\bFailed\b/g, '失敗'],
      [/\bfailed\b/g, '失敗'],
      [/\bSave failed:/g, '儲存失敗：'],
      [/\bPreview failed:/g, '預覽失敗：'],
      [/\bUpdate failed:/g, '更新失敗：'],
      [/\bCreate failed:/g, '建立失敗：'],
      [/\bMaterialize failed:/g, '產出失敗：'],
      [/\bLoading…/g, '載入中…'],
      [/\bLoading\.\.\./g, '載入中…'],
      [/\bUnavailable\b/g, '無法使用'],
      [/\bChannel #/g, '頻道 #'],
      [/\bPackage #/g, '封裝 #'],
      [/\bProgram #/g, '節目 #'],
      [/\bEncoder #/g, '編碼器 #'],
      [/\bVariant /g, '變體 '],
      [/\bStreams\b/g, '串流'],
      [/\bstreams\b/g, '串流'],
      [/\bcaptions\b/g, '字幕'],
      [/\bcues\b/g, '字幕提示'],
      [/^Webhook #(\d+) created\.$/, 'Webhook #$1 已建立。'],
      [/^Webhook #(\d+) updated\.$/, 'Webhook #$1 已更新。'],
      [/^Webhook #(\d+) removed\.$/, 'Webhook #$1 已移除。'],
      [/^Test delivery queued for webhook #(\d+) \((.*)\)\.$/, '已為 Webhook #$1 排入測試遞送（$2）。'],
      [/^Test delivery failed — (.*)$/, '測試遞送失敗 — $1'],
      [/^Remove webhook failed — (.*)$/, '移除 Webhook 失敗 — $1'],
      [/^Load webhooks failed: (.*)$/, '載入 Webhook 失敗：$1'],
      [/^(\d+) shown of (\d+) retained \(newest first, max (\d+)\)\.$/, '顯示 $1 筆，保留 $2 筆（最新在前，上限 $3）。'],
      [/^delivered (\d+) · failed (\d+) · dropped (\d+) · attempts (\d+)$/, '已送達 $1 · 失敗 $2 · 已丟棄 $3 · 嘗試 $4'],
    ],
  };

  function currentLang() {
    return app.lang === 'zh-Hant' ? 'zh-Hant' : 'en';
  }

  function t(text) {
    const key = String(text);
    if (currentLang() === 'en') return key;
    const dict = I18N[currentLang()];
    return dict && Object.prototype.hasOwnProperty.call(dict, key) ? dict[key] : key;
  }

  /** Translate static labels plus dynamic status/toast/tooltip strings. */
  function translateDynamic(text) {
    const key = String(text);
    if (currentLang() === 'en') return key;
    const dict = I18N[currentLang()];
    if (dict && Object.prototype.hasOwnProperty.call(dict, key)) return dict[key];
    let out = key;
    for (const [pattern, replacement] of DYNAMIC_RULES[currentLang()] || []) {
      pattern.lastIndex = 0;
      out = out.replace(pattern, replacement);
    }
    return out;
  }

  function localizeTextNode(node) {
    const currentValue = node.nodeValue;
    if (node.__i18nSource === undefined || currentValue !== node.__i18nApplied) {
      node.__i18nSource = currentValue;
    }
    const raw = node.__i18nSource;
    const trimmed = raw.trim();
    if (!trimmed) return;
    let next = raw;
    if (currentLang() !== 'en') {
      const translated = translateDynamic(trimmed);
      if (translated !== trimmed) {
        const lead = raw.slice(0, raw.indexOf(trimmed));
        const trail = raw.slice(raw.indexOf(trimmed) + trimmed.length);
        next = lead + translated + trail;
      }
    }
    if (node.nodeValue !== next) node.nodeValue = next;
    node.__i18nApplied = next;
  }

  /** Translate tooltip/placeholder/aria-label attributes on an element. */
  function localizeElementAttrs(el) {
    if (!el || el.nodeType !== 1) return;
    if (!el.__i18nAttrSource) el.__i18nAttrSource = {};
    if (!el.__i18nAttrApplied) el.__i18nAttrApplied = {};
    for (const attr of ['title', 'placeholder', 'aria-label']) {
      const current = el.getAttribute(attr);
      if (current === null) continue;
      const applied = el.__i18nAttrApplied[attr];
      if (el.__i18nAttrSource[attr] === undefined || (applied !== undefined && current !== applied)) {
        el.__i18nAttrSource[attr] = current;
      }
      const source = el.__i18nAttrSource[attr];
      const next = currentLang() === 'en' ? source : translateDynamic(source);
      if (current !== next) el.setAttribute(attr, next);
      el.__i18nAttrApplied[attr] = next;
    }
  }

  /** Translate text nodes and translatable attributes under `root`. */
  function translateTree(root) {
    if (!root) return;
    if (root.nodeType === 3) { localizeTextNode(root); return; }
    if (root.nodeType !== 1 && root.nodeType !== 11) return;
    if (root.nodeType === 1 && ['SCRIPT', 'STYLE', 'TEXTAREA', 'NOSCRIPT'].includes(root.tagName)) return;
    if (root.nodeType === 1) localizeElementAttrs(root);
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, null);
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    for (const node of nodes) {
      const parent = node.parentElement;
      if (!parent || ['SCRIPT', 'STYLE', 'TEXTAREA', 'NOSCRIPT'].includes(parent.tagName)) continue;
      if (parent.closest('[data-no-i18n]')) continue;
      localizeTextNode(node);
      localizeElementAttrs(parent);
    }
    if (root.querySelectorAll) {
      for (const el of root.querySelectorAll('[title],[placeholder],[aria-label]')) {
        if (el.closest('[data-no-i18n]')) continue;
        localizeElementAttrs(el);
      }
    }
  }

  /** Set text content and immediately localize it (for status lines/pills). */
  function setLocalizedText(id, text) {
    const node = $(id);
    if (!node) return;
    node.textContent = String(text);
    if (node.firstChild && node.firstChild.nodeType === 3) localizeTextNode(node.firstChild);
  }

  /** Re-translate a workspace screen after dynamic rendering (zh-Hant only). */
  function translateScreen(name) {
    if (currentLang() === 'en') return;
    const node = document.querySelector(`[data-screen="${name}"]`);
    if (node) translateTree(node);
  }

  function applyLanguage(lang) {
    app.lang = SUPPORTED_LANGS.includes(lang) ? lang : 'en';
    try { localStorage.setItem(LANG_KEY, app.lang); } catch (_) { /* storage unavailable */ }
    document.documentElement.lang = app.lang === 'zh-Hant' ? 'zh-Hant' : 'en';
    const select = $('language-select');
    if (select && select.value !== app.lang) select.value = app.lang;
    translateTree(document.body);
    if (app.view === 'signin') document.title = `${t('Sign In')} · OpenCapture Stream`;
    else if (app.screen) document.title = `${t(SCREEN_TITLES[app.screen] || 'OpenCapture Stream')} · OpenCapture Stream`;
    else document.title = 'OpenCapture Stream';
  }

  function initLanguage() {
    let stored = LANG_DEFAULT;
    try {
      const saved = localStorage.getItem(LANG_KEY);
      if (saved && SUPPORTED_LANGS.includes(saved)) stored = saved;
    } catch (_) { /* storage unavailable: default English */ }
    app.lang = stored;
    applyLanguage(stored);
  }

  const STATE_CLASSES = {
    Waiting: 'waiting',
    Queued: 'queued',
    Recording: 'recording',
    Pending: 'pending',
    Complete: 'complete',
    Failed: 'failed',
  };
  const WORKER_KINDS = [
    ['program', 'Program'],
    ['encode', 'Encode'],
    ['preview', 'Preview'],
  ];
  const NEXT_ACTION = { Waiting: 'start', Recording: 'stop', Pending: 'complete' };

  const COMMANDS = [
    'GetLiveStreamVersion',
    'GetLiveSourceVersion',
    'Authenticate',
    'GetUser',
    'GetChannels',
    'SubscribeChannels',
    'GetChannel',
    'SyncAndGetChannel',
    'AddChannel',
    'UpdateChannel',
    'RemoveChannel',
    'DescribeChannel',
    'RequestChannelPreview',
    'GetSources',
    'AddSource',
    'UpdateSource',
    'RemoveSource',
    'GetPrograms',
    'AddProgram',
    'UpdateProgram',
    'RemoveProgram',
    'GetSchedules',
    'AddSchedule',
    'RemoveSchedule',
  ];
  const PRESET_DATA = {
    GetLiveStreamVersion: {},
    GetLiveSourceVersion: {},
    Authenticate: { Name: 'admin', Password: 'demo' },
    GetUser: {},
    GetChannels: {},
    SubscribeChannels: {},
    GetChannel: { value: 1 },
    SyncAndGetChannel: { value: 1 },
    AddChannel: { Name: 'Studio C', Source: 'sdi://3', Description: 'Created over the command protocol' },
    UpdateChannel: { value: 1, Description: 'Updated description', Program: 'News' },
    RemoveChannel: { value: 1 },
    DescribeChannel: { value: 1 },
    RequestChannelPreview: { value: 1 },
    GetSources: {},
    AddSource: { Name: 'Studio Cam', Kind: 'SDI', Url: 'sdi://1', Config: {} },
    UpdateSource: { value: 1, Name: 'Studio Cam A', Kind: 'NDI', Url: 'ndi://studio' },
    RemoveSource: { value: 1 },
    GetPrograms: {},
    AddProgram: { Name: 'News', Description: 'Evening bulletin', Renditions: ['1080p', '720p'] },
    UpdateProgram: { value: 1, Description: 'Late bulletin' },
    RemoveProgram: { value: 1 },
    GetSchedules: {},
    AddSchedule: { channel_id: 1, start_ms: 1700000000000, note: 'Opening show' },
    RemoveSchedule: { value: 1 },
  };

  const app = {
    version: '',
    packageQrToken: 0,
    captionPreviewCues: [],
    captionPreviewCueSource: '',
    captionDialogTimer: null,
    service: '',
    identityLoaded: false,
    session: null,
    view: null,
    screen: null,
    channels: [],
    channelsLoaded: false,
    channelError: '',
    selectedChannel: null,
    channelActionMsg: null,
    busy: new Set(),
    workers: { workers: [], active: 0, total: 0 },
    workersLoaded: false,
    workersError: '',
    outputs: null,
    outputsLoaded: false,
    outputsError: '',
    outputsFormDirty: false,
    importedSecretPresent: false,
    snmp: null,
    snmpState: 'loading',
    snmpError: '',
    webhooks: [],
    webhookEvents: [],
    webhookDeliveries: [],
    webhookSelectedEvents: ['*'],
    webhookLoaded: false,
    webhookError: '',
    sources: [],
    sourcesLoaded: false,
    sourcesError: '',
    selectedSource: null,
    editingSource: null,
    programs: [],
    programsLoaded: false,
    programsError: '',
    selectedProgram: null,
    editingProgram: null,
    assets: [],
    assetsLoaded: false,
    assetsError: '',
    schedules: [],
    schedulesLoaded: false,
    schedulesError: '',
    selectedScheduleDate: '',
    settings: null,
    settingsLoaded: false,
    settingsError: '',
    settingsDraft: null,
    selectedEncoder: null,
    online: null,
    refreshing: false,
    pendingRefresh: false,
    sig: {
      channels: '',
      workers: '',
      outputs: '',
      snmp: '',
      sources: '',
      programs: '',
      assets: '',
      schedules: '',
      encoders: '',
      packages: '',
    },
    packages: [],
    packagesLoaded: false,
    packagesError: '',
    selectedPackage: null,
    editingPackage: null,
    variantDraft: null,
    packageConfigDirty: false,
    packagePreview: { packageId: null, data: null, variantId: '' },
    materialize: { id: null, data: null, error: '', loading: false },
    livePublish: { jobs: [], selectedId: null, loaded: false, error: '', maxRunning: null, protocols: [] },
    encoders: [],
    encodersLoaded: false,
    encodersError: '',
    presets: [],
    editingEncoder: null,
    editingStream: null,
    depth: { programId: null, rendition: 0, segment: 0, material: 0, guides: true, labels: true },
    editingRendition: null,
    editingSegment: null,
    editingMaterial: null,
    editingConditions: null,
    resourceTarget: null,
    resourceSelection: '',
    resourceKindFilter: 'all',
    resourceQuery: '',
    editingVariant: null,
    editingScheduleId: null,
    captionPreviewChannelId: null,
    captionTimer: null,
    captionCueIndex: 0,
    captionMuted: false,
    captions: { machine: 'local', channelId: null, data: null, cues: [] },
    channelDialogPackages: [],
    lang: LANG_DEFAULT,
    lastUpdated: null,
    consoleTouched: false,
    pendingRoute: null,
    authInfo: null,
    calendarMonth: null,
    channelDialogMode: 'create',
    channelDialogId: null,
    lastFocus: null,
  };

  const $ = (id) => document.getElementById(id);

  /* ---------- tiny DOM helper (text nodes only) ---------- */

  function el(tag, attrs, ...children) {
    const node = document.createElement(tag);
    if (attrs) {
      for (const [key, value] of Object.entries(attrs)) {
        if (value === null || value === undefined || value === false) continue;
        if (key === 'class') node.className = value;
        else if (key === 'text') node.textContent = value;
        else if (key === 'dataset') Object.assign(node.dataset, value);
        else if (key.startsWith('on') && typeof value === 'function') node.addEventListener(key.slice(2), value);
        else if (value === true) node.setAttribute(key, '');
        else node.setAttribute(key, String(value));
      }
    }
    appendChildren(node, children);
    return node;
  }

  function appendChildren(node, children) {
    for (const child of children) {
      if (child === null || child === undefined || child === false) continue;
      if (Array.isArray(child)) appendChildren(node, child);
      else node.append(child instanceof Node ? child : document.createTextNode(String(child)));
    }
  }

  function capitalize(text) {
    return text ? text.charAt(0).toUpperCase() + text.slice(1) : '';
  }

  function display(value) {
    return typeof value === 'string' && value.trim() !== '' ? value : '—';
  }

  function errorMessage(reason) {
    if (!reason) return 'Unknown error';
    return reason.message || String(reason);
  }

  function formatTime(date) {
    try {
      return date.toLocaleTimeString([], { hour12: false });
    } catch (_) {
      return date.toISOString().slice(11, 19);
    }
  }

  /* ---------- same-origin JSON client ---------- */

  async function fetchJson(path, options = {}) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
    const { skipAuthRedirect = false, ...fetchOptions } = options;
    const headers = new Headers(fetchOptions.headers || {});
    if (app.session && app.session.token) headers.set('token', String(app.session.token));
    try {
      const response = await fetch(path, { cache: 'no-store', ...fetchOptions, headers, signal: controller.signal });
      const text = await response.text();
      let body = null;
      if (text) {
        try {
          body = JSON.parse(text);
        } catch (_) {
          body = null;
        }
      }
      if (!response.ok) {
        const detail = body && typeof body.error === 'string' ? body.error : `HTTP ${response.status}${response.statusText ? ' ' + response.statusText : ''}`;
        const err = new Error(detail);
        err.status = response.status;
        err.body = body;
        if (response.status === 401 && app.session && path !== '/api/login' && !skipAuthRedirect) {
          handleExpiredSession();
        }
        throw err;
      }
      if (body === null) {
        const err = new Error('response was not valid JSON');
        err.status = response.status;
        throw err;
      }
      return body;
    } catch (err) {
      if (err && err.name === 'AbortError') throw new Error(`request timed out after ${FETCH_TIMEOUT_MS} ms`);
      throw err;
    } finally {
      clearTimeout(timer);
    }
  }

  function handleExpiredSession() {
    if (!app.session) return;
    clearSessionStorage();
    app.session = null;
    app.selectedChannel = null;
    stopCaptionPreview();
    if ($('screen-captions')) $('screen-captions').hidden = true;
    app.busy.clear();
    if (location.hash !== SIGNIN_HASH) location.replace(SIGNIN_HASH);
    showSignIn();
    toast('Session expired or token rejected. Sign in again.', 'error');
  }

  /* ---------- toasts ---------- */

  function toast(message, kind = 'info') {
    const region = $('toast-region');
    while (region.children.length >= 3) region.firstElementChild.remove();
    const node = el('div', { class: `toast toast-${kind}` },
      el('span', { class: 'toast-dot', 'aria-hidden': 'true' }),
      el('span', { text: translateDynamic(message) }));
    region.append(node);
    setTimeout(() => {
      node.classList.add('leaving');
      setTimeout(() => node.remove(), 230);
    }, 3800);
  }

  /* ---------- auth gate + hash routing ---------- */

  function saveSession(session) {
    app.session = session;
    try {
      sessionStorage.setItem(SESSION_KEY, JSON.stringify(session));
      localStorage.setItem(PERSIST_SESSION_KEY, JSON.stringify(session));
    } catch (_) {
      /* session stays in memory for this page load */
    }
  }

  function clearSessionStorage() {
    try {
      sessionStorage.removeItem(SESSION_KEY);
      localStorage.removeItem(PERSIST_SESSION_KEY);
    } catch (_) {
      /* ignore */
    }
  }

  function normalizeSession(parsed) {
    if (!parsed || typeof parsed !== 'object') return null;
    const username = typeof parsed.username === 'string' ? parsed.username.trim() : '';
    if (!username) return null;
    const expiresAt = Number(parsed.expiresAt);
    if (Number.isFinite(expiresAt) && expiresAt > 0 && expiresAt <= Date.now()) return null;
    return {
      username,
      signedInAt: parsed.signedInAt || new Date().toISOString(),
      demo: parsed.demo === undefined ? !parsed.token : Boolean(parsed.demo),
      remember: Boolean(parsed.remember),
      token: typeof parsed.token === 'string' ? parsed.token : '',
      userId: typeof parsed.userId === 'string' ? parsed.userId : '',
      role: typeof parsed.role === 'string' ? parsed.role : '',
      apiAccess: parsed.apiAccess !== false,
      expiresAt: Number.isFinite(expiresAt) && expiresAt > 0 ? expiresAt : 0,
    };
  }

  function loadSession() {
    try {
      const raw = sessionStorage.getItem(SESSION_KEY);
      if (raw) {
        const session = normalizeSession(JSON.parse(raw));
        if (session) return session;
        sessionStorage.removeItem(SESSION_KEY);
      }
    } catch (_) {
      /* storage unavailable or corrupt: fall through to persistent session */
    }
    try {
      const raw = localStorage.getItem(PERSIST_SESSION_KEY);
      if (!raw) return null;
      const session = normalizeSession(JSON.parse(raw));
      if (!session) {
        localStorage.removeItem(PERSIST_SESSION_KEY);
        return null;
      }
      session.restored = true;
      try { sessionStorage.setItem(SESSION_KEY, JSON.stringify(session)); } catch (_) { /* tab storage unavailable */ }
      return session;
    } catch (_) {
      return null;
    }
  }

  async function refreshAuthInfo() {
    try {
      const info = await fetchJson('/api/auth', { skipAuthRedirect: true });
      app.authInfo = info;
      updateSigninModeNote();
      updateStaticInfo();
      return info;
    } catch (_) {
      return null;
    }
  }

  function updateSigninModeNote() {
    const note = $('signin-mode-note');
    if (!note) return;
    const info = app.authInfo;
    if (!info) return;
    if (info.users_configured) {
      const enforced = info.effective_require_api_token
        ? 'REST API calls require a valid session token (require_api_token is on).'
        : 'REST token enforcement is optional and currently off (require_api_token is off).';
      note.textContent = `Server accounts: ${info.users_count} stored user${info.users_count === 1 ? '' : 's'}. Passwords are verified with PBKDF2 on the server and sign-in issues an expiring session token (8 hours, or 7 days with Remember Me). ${enforced}`;
    } else {
      note.textContent = 'Local demo fallback: no server users are configured yet. Use admin with any non-empty password. Create a stored user (POST /api/users) to switch this gate to server-side PBKDF2 sign-in.';
    }
  }

  async function verifyStoredSession() {
    if (!app.session || app.session.demo || !app.session.token) return;
    try {
      const info = await fetchJson('/api/session', { skipAuthRedirect: true });
      if (info && info.user) {
        app.session.username = String(info.user.name || app.session.username);
        app.session.role = String(info.role || '');
        app.session.apiAccess = info.api_access !== false;
        if (Number.isFinite(Number(info.expires_at_ms))) app.session.expiresAt = Number(info.expires_at_ms);
        saveSession(app.session);
        updateStaticInfo();
      }
    } catch (err) {
      if (err && err.status === 401) {
        clearSessionStorage();
        app.session = null;
        if (location.hash !== SIGNIN_HASH) location.replace(SIGNIN_HASH);
        showSignIn();
        toast('Session expired. Sign in again.', 'error');
      }
    }
  }

  function currentHashPath() {
    return location.hash.replace(/^#/, '');
  }

  function applyRoute() {
    const path = currentHashPath();
    if (!app.session) {
      if (path !== '/signin') {
        app.pendingRoute = path;
        location.replace(SIGNIN_HASH);
        return;
      }
      showSignIn();
      return;
    }
    if (!path || path === '/' || path === '/signin') {
      location.replace(HOME_HASH);
      return;
    }
    const captionMatch = /^\/live\/captions\/([^/]+)\/(\d+)$/.exec(path);
    if (captionMatch) {
      showCaptionsScreen(captionMatch[1], Number(captionMatch[2]));
      return;
    }
    let screen = null;
    for (const [key, route] of Object.entries(ROUTES)) {
      if (route === path) screen = key;
    }
    if (!screen) {
      location.replace(HOME_HASH);
      return;
    }
    showScreen(screen);
  }

  function showSignIn() {
    const entering = app.view !== 'signin';
    app.view = 'signin';
    app.screen = null;
    closeMenus();
    for (const dialog of document.querySelectorAll('dialog.modal[open]')) dialog.close();
    if (!$('console-drawer').hidden) closeConsole();
    if ($('screen-captions')) $('screen-captions').hidden = true;
    $('app-shell').hidden = true;
    $('view-signin').hidden = false;
    document.title = `${t('Sign In')} · OpenCapture Stream`;
    $('signin-version').textContent = `v${app.version || '0.1.0'}`;
    updateSigninModeNote();
    refreshAuthInfo();
    if (entering) {
      $('signin-error').textContent = '';
      $('signin-password').value = '';
      $('signin-username').value = '';
      $('signin-remember').checked = false;
      try {
        const remembered = sessionStorage.getItem(REMEMBER_KEY);
        if (remembered) {
          $('signin-username').value = remembered;
          $('signin-remember').checked = true;
          $('signin-password').focus();
        } else {
          $('signin-username').focus();
        }
      } catch (_) {
        $('signin-username').focus();
      }
    }
  }

  async function handleSignIn(event) {
    event.preventDefault();
    const usernameInput = $('signin-username');
    const passwordInput = $('signin-password');
    const error = $('signin-error');
    const username = usernameInput.value.trim();
    const password = passwordInput.value;
    if (!username || !password) {
      error.textContent = 'Enter both username and password.';
      (username ? passwordInput : usernameInput).focus();
      return;
    }
    error.textContent = '';
    const submit = event.target && event.target.querySelector ? event.target.querySelector('button[type="submit"]') : null;
    if (submit) submit.disabled = true;
    try {
      let info = app.authInfo;
      if (!info) {
        try {
          info = await fetchJson('/api/auth', { skipAuthRedirect: true });
          app.authInfo = info;
          updateSigninModeNote();
        } catch (_) {
          info = null;
        }
      }
      const remember = $('signin-remember').checked;
      const signedInAt = new Date().toISOString();
      let session = null;
      if (info && info.users_configured) {
        try {
          const reply = await fetchJson('/api/login', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ username, password, remember }),
            skipAuthRedirect: true,
          });
          if (info.effective_require_api_token && reply.api_access === false) {
            error.textContent = 'Signed in, but this account lacks ApiAccess while REST token enforcement (require_api_token) is enabled.';
            return;
          }
          const user = reply.user && typeof reply.user === 'object' ? reply.user : {};
          session = {
            username: String(user.name || username),
            signedInAt,
            demo: false,
            remember,
            token: String(reply.token || ''),
            userId: String(user.identifier || user.id || ''),
            role: String(reply.role || user.role || ''),
            apiAccess: reply.api_access !== false,
            expiresAt: Number(reply.expires_at_ms) || (Date.now() + SESSION_TTL_MS),
          };
        } catch (err) {
          if (err && err.status === 401) {
            error.textContent = 'Invalid credentials.';
            passwordInput.select();
          } else if (err && err.status === 409 && err.body && err.body.demo_fallback) {
            info = { ...info, users_configured: false, demo_fallback: true };
            app.authInfo = info;
          } else {
            error.textContent = `Sign in failed: ${err.message || err}`;
            passwordInput.select();
          }
          if (!session) return;
        }
      }
      if (!session) {
        const demoAllowed = !info || info.demo_fallback || !info.users_configured;
        if (!demoAllowed) {
          error.textContent = 'Sign in failed: the auth service did not answer.';
          return;
        }
        if (username !== DEMO_USERNAME) {
          error.textContent = 'Invalid credentials. In local demo mode use admin with any non-empty password.';
          usernameInput.focus();
          return;
        }
        session = {
          username,
          signedInAt,
          demo: true,
          remember,
          token: '',
          userId: '',
          role: 'Administrator',
          apiAccess: true,
          expiresAt: Date.now() + SESSION_TTL_MS,
        };
      }
      saveSession(session);
      try {
        if (remember) sessionStorage.setItem(REMEMBER_KEY, username);
        else sessionStorage.removeItem(REMEMBER_KEY);
      } catch (_) { /* ignore */ }
      passwordInput.value = '';
      $('account-name').textContent = session.username;
      updateStaticInfo();
      const pending = app.pendingRoute && app.pendingRoute.startsWith('/live/') ? `#${app.pendingRoute}` : HOME_HASH;
      app.pendingRoute = null;
      location.hash = pending;
      applyRoute();
      if (!session.demo) toast(`Signed in as ${session.username} (${session.role || 'user'}).`, 'ok');
    } finally {
      if (submit) submit.disabled = false;
    }
  }

  async function signOut() {
    closeMenus();
    const token = app.session && app.session.token ? app.session.token : '';
    if (token) {
      try {
        await fetchJson('/api/logout', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ token }),
          skipAuthRedirect: true,
        });
      } catch (_) { /* best effort: local session is cleared regardless */ }
    }
    clearSessionStorage();
    app.session = null;
    app.selectedChannel = null;
    app.channelActionMsg = null;
    stopCaptionPreview();
    if ($('screen-captions')) $('screen-captions').hidden = true;
    app.busy.clear();
    if (location.hash !== SIGNIN_HASH) location.replace(SIGNIN_HASH);
    showSignIn();
    toast('Signed out.', 'info');
  }

  function showScreen(screen) {
    closeMenus();
    const entering = app.view !== screen;
    app.view = screen;
    app.screen = screen;
    $('view-signin').hidden = true;
    $('app-shell').hidden = false;
    for (const link of document.querySelectorAll('.nav-link[data-route]')) {
      const active = link.dataset.route === screen;
      link.classList.toggle('is-active', active);
      if (active) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    }
    for (const section of document.querySelectorAll('[data-screen]')) {
      section.hidden = section.dataset.screen !== screen;
    }
    const captionScreen = $('screen-captions');
    if (captionScreen) captionScreen.hidden = true;
    stopCaptionPreview();
    document.title = `${t(SCREEN_TITLES[screen] || 'OpenCapture Stream')} · OpenCapture Stream`;
    if (entering) window.scrollTo(0, 0);
    updateStaticInfo();
    if (entering && app.session) refreshAll();
  }

  /* ---------- menus / dialog helpers / drawer ---------- */

  function closeMenus() {
    for (const [buttonId, menuId] of [['account-button', 'account-menu'], ['overflow-button', 'overflow-menu']]) {
      const menu = $(menuId);
      const button = $(buttonId);
      if (menu) menu.hidden = true;
      if (button) button.setAttribute('aria-expanded', 'false');
    }
  }

  function toggleMenu(buttonId, menuId) {
    const menu = $(menuId);
    if (!menu) return;
    const willOpen = menu.hidden;
    closeMenus();
    if (willOpen) {
      menu.hidden = false;
      $(buttonId).setAttribute('aria-expanded', 'true');
    }
  }

  function openDialog(id) {
    const dialog = $(id);
    if (dialog && !dialog.open) {
      dialog.showModal();
      translateTree(dialog);
    }
  }

  function closeDialog(id) {
    const dialog = $(id);
    if (dialog && dialog.open) dialog.close();
  }

  function openConsole() {
    closeMenus();
    if (!$('console-drawer').hidden) return;
    app.lastFocus = document.activeElement && typeof document.activeElement.focus === 'function' ? document.activeElement : null;
    $('console-drawer').hidden = false;
    $('console-backdrop').hidden = false;
    $('console-close').focus();
  }

  function closeConsole() {
    if ($('console-drawer').hidden) return;
    $('console-drawer').hidden = true;
    $('console-backdrop').hidden = true;
    const target = app.lastFocus;
    app.lastFocus = null;
    if (target && document.contains(target) && typeof target.focus === 'function') target.focus();
  }

  function wireTablist(tablist, tabSelector, activate) {
    if (!tablist) return;
    tablist.addEventListener('keydown', (event) => {
      const tabs = Array.from(tablist.querySelectorAll(tabSelector));
      const index = tabs.indexOf(document.activeElement);
      if (index < 0) return;
      let next = null;
      if (event.key === 'ArrowRight') next = (index + 1) % tabs.length;
      else if (event.key === 'ArrowLeft') next = (index - 1 + tabs.length) % tabs.length;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = tabs.length - 1;
      if (next === null) return;
      event.preventDefault();
      tabs[next].focus();
      activate(tabs[next]);
    });
  }

  /* ---------- identity + polling ---------- */

  async function loadIdentity() {
    if (app.identityLoaded) return;
    try {
      const [health, version] = await Promise.all([fetchJson('/health'), fetchJson('/api/version')]);
      if (health && typeof health.service === 'string') app.service = health.service;
      if (version && typeof version.version === 'string') app.version = version.version;
      app.identityLoaded = true;
      const label = `v${app.version || '0.0.0'}`;
      $('service-name').textContent = app.service || 'OpenCapture Stream Service';
      $('version-pill').textContent = label;
      $('signin-version').textContent = label;
      $('about-version').textContent = label;
      $('about-service').textContent = app.service || 'OpenCapture Stream Service';
      $('version-pill').title = `${(version && version.name) || 'OpenCapture Stream'} ${app.version || ''}`.trim();
      if (!app.consoleTouched) runConsole(false);
    } catch (_) {
      // Header keeps the static own-brand defaults; the next poll retries.
    }
  }

  async function refreshAll(manual = false) {
    if (!app.session) return;
    if (app.refreshing) {
      app.pendingRefresh = true;
      return;
    }
    app.refreshing = true;
    try {
      if (!app.identityLoaded) await loadIdentity();

      const [channelsRes, workersRes, outputsRes, snmpRes, sourcesRes, programsRes, assetsRes, schedulesRes, settingsRes, packagesRes, encodersRes, livePublishRes] = await Promise.allSettled([
        fetchJson('/api/channels'),
        fetchJson('/api/workers'),
        fetchJson('/api/outputs/config'),
        fetchJson('/api/snmp'),
        fetchJson('/api/sources'),
        fetchJson('/api/programs'),
        fetchJson('/api/assets'),
        fetchJson('/api/schedules'),
        fetchJson('/api/settings'),
        fetchJson('/api/packages'),
        fetchJson('/api/encoders'),
        fetchJson('/api/live/publish'),
      ]);

      if (channelsRes.status === 'fulfilled' && channelsRes.value && Array.isArray(channelsRes.value.channels)) {
        app.channels = channelsRes.value.channels;
        app.channelsLoaded = true;
        app.channelError = '';
      } else {
        app.channelsLoaded = false;
        app.channelError = errorMessage(channelsRes.status === 'rejected' ? channelsRes.reason : null);
      }

      if (workersRes.status === 'fulfilled' && workersRes.value && Array.isArray(workersRes.value.workers)) {
        const value = workersRes.value;
        app.workers = {
          workers: value.workers,
          active: Number.isFinite(value.active) ? value.active : 0,
          total: Number.isFinite(value.total) ? value.total : value.workers.length,
        };
        app.workersLoaded = true;
        app.workersError = '';
      } else {
        app.workersLoaded = false;
        app.workersError = errorMessage(workersRes.status === 'rejected' ? workersRes.reason : null);
      }

      if (outputsRes.status === 'fulfilled' && outputsRes.value && outputsRes.value.outputs && typeof outputsRes.value.outputs === 'object') {
        app.outputs = outputsRes.value.outputs;
        app.outputsLoaded = true;
        app.outputsError = '';
      } else {
        app.outputsLoaded = false;
        app.outputsError = errorMessage(outputsRes.status === 'rejected' ? outputsRes.reason : null);
      }

      if (snmpRes.status === 'fulfilled' && snmpRes.value && typeof snmpRes.value === 'object') {
        app.snmp = snmpRes.value;
        app.snmpState = 'present';
        app.snmpError = '';
      } else if (snmpRes.status === 'rejected' && snmpRes.reason && snmpRes.reason.status === 404) {
        app.snmp = null;
        app.snmpState = 'absent';
        app.snmpError = '';
      } else {
        app.snmp = null;
        app.snmpState = 'error';
        app.snmpError = errorMessage(snmpRes.status === 'rejected' ? snmpRes.reason : null);
      }

      if (sourcesRes.status === 'fulfilled' && sourcesRes.value && Array.isArray(sourcesRes.value.sources)) {
        app.sources = sourcesRes.value.sources;
        app.sourcesLoaded = true;
        app.sourcesError = '';
      } else {
        app.sourcesLoaded = false;
        app.sourcesError = errorMessage(sourcesRes.status === 'rejected' ? sourcesRes.reason : null);
      }

      if (programsRes.status === 'fulfilled' && programsRes.value && Array.isArray(programsRes.value.programs)) {
        app.programs = programsRes.value.programs;
        app.programsLoaded = true;
        app.programsError = '';
      } else {
        app.programsLoaded = false;
        app.programsError = errorMessage(programsRes.status === 'rejected' ? programsRes.reason : null);
      }

      if (assetsRes.status === 'fulfilled' && assetsRes.value && Array.isArray(assetsRes.value.assets)) {
        app.assets = assetsRes.value.assets;
        app.assetsLoaded = true;
        app.assetsError = '';
      } else {
        app.assetsLoaded = false;
        app.assetsError = errorMessage(assetsRes.status === 'rejected' ? assetsRes.reason : null);
      }

      if (schedulesRes.status === 'fulfilled' && schedulesRes.value && Array.isArray(schedulesRes.value.schedules)) {
        app.schedules = schedulesRes.value.schedules;
        app.schedulesLoaded = true;
        app.schedulesError = '';
      } else {
        app.schedulesLoaded = false;
        app.schedulesError = errorMessage(schedulesRes.status === 'rejected' ? schedulesRes.reason : null);
      }

      if (settingsRes.status === 'fulfilled' && settingsRes.value && settingsRes.value.settings && typeof settingsRes.value.settings === 'object') {
        app.settings = settingsRes.value.settings;
        app.settingsLoaded = true;
        app.settingsError = '';
      } else {
        app.settingsLoaded = false;
        app.settingsError = errorMessage(settingsRes.status === 'rejected' ? settingsRes.reason : null);
      }

      if (packagesRes.status === 'fulfilled' && packagesRes.value && Array.isArray(packagesRes.value.packages)) {
        app.packages = packagesRes.value.packages;
        app.packagesLoaded = true;
        app.packagesError = '';
      } else {
        app.packagesLoaded = false;
        app.packagesError = errorMessage(packagesRes.status === 'rejected' ? packagesRes.reason : null);
      }

      if (encodersRes.status === 'fulfilled' && encodersRes.value && Array.isArray(encodersRes.value.encoders)) {
        app.encoders = encodersRes.value.encoders;
        app.presets = Array.isArray(encodersRes.value.presets) ? encodersRes.value.presets : app.presets;
        app.encodersLoaded = true;
        app.encodersError = '';
      } else {
        app.encodersLoaded = false;
        app.encodersError = errorMessage(encodersRes.status === 'rejected' ? encodersRes.reason : null);
      }

      if (livePublishRes.status === 'fulfilled' && livePublishRes.value && Array.isArray(livePublishRes.value.jobs)) {
        applyLivePublishPayload(livePublishRes.value);
      } else {
        app.livePublish.loaded = false;
        app.livePublish.error = errorMessage(livePublishRes.status === 'rejected' ? livePublishRes.reason : null);
      }

      const snmpAbsent = snmpRes.status === 'rejected' && snmpRes.reason && snmpRes.reason.status === 404;
      const reachable = channelsRes.status === 'fulfilled' || workersRes.status === 'fulfilled' || outputsRes.status === 'fulfilled' || sourcesRes.status === 'fulfilled' || programsRes.status === 'fulfilled' || assetsRes.status === 'fulfilled' || schedulesRes.status === 'fulfilled' || settingsRes.status === 'fulfilled' || packagesRes.status === 'fulfilled' || encodersRes.status === 'fulfilled' || snmpAbsent || snmpRes.status === 'fulfilled';
      app.online = reachable;
      if (reachable) app.lastUpdated = new Date();
      setConnection(reachable);
      renderAll();
      if (manual) toast(reachable ? 'Dashboard refreshed.' : 'Refresh failed — the service did not answer.', reachable ? 'ok' : 'error');
    } finally {
      app.refreshing = false;
      if (app.pendingRefresh) {
        app.pendingRefresh = false;
        if (app.session) refreshAll(false);
      }
    }
  }

  function setConnection(online) {
    const conn = $('conn');
    conn.classList.toggle('online', online);
    conn.classList.toggle('offline', !online);
    $('conn-label').textContent = online ? 'Connected' : 'Offline · retrying';
  }

  function renderAll() {
    updateHeader();
    renderChannels();
    renderEncoders();
    renderWorkers();
    renderOutputs();
    renderPackages();
    renderLivePublish();
    renderSnmp();
    renderSources();
    renderPrograms();
    renderAssets();
    renderSchedules();
    updateStaticInfo();
    $('last-updated').textContent = app.lastUpdated ? `Updated ${formatTime(app.lastUpdated)}` : 'Updated —';
  }

  function updateHeader() {
    const loaded = app.workersLoaded;
    const active = loaded ? app.workers.active : null;
    $('worker-count').textContent = active === null ? '—' : String(active);
    $('worker-total').textContent = loaded ? String(app.workers.total) : '—';
    const on = active !== null && active > 0;
    $('tally').classList.toggle('on', on);
    $('tally-label').textContent = on ? 'ON AIR' : 'IDLE';
    $('nav-worker-count').textContent = loaded ? String(active) : '–';
    $('nav-channel-count').textContent = app.channelsLoaded ? String(app.channels.length) : '–';
  }

  function updateStaticInfo() {
    const host = location.host || '127.0.0.1';
    $('about-endpoint').textContent = host;
    $('settings-current-endpoint').textContent = host;
    if (app.session) $('account-name').textContent = app.session.username;
    if (app.channelsLoaded) {
      const recording = app.channels.filter((channel) => channel && channel.state === 'Recording').length;
      $('about-channels').textContent = `${app.channels.length} ${app.channels.length === 1 ? 'channel' : 'channels'} (${recording} recording)`;
    } else {
      $('about-channels').textContent = '—';
    }
    $('about-workers').textContent = app.workersLoaded ? `${app.workers.active} active / ${app.workers.total} total` : '—';
    const authMode = $('about-auth-mode');
    if (authMode) {
      const info = app.authInfo;
      const users = info ? (info.users_configured ? `${info.users_count} stored user${info.users_count === 1 ? '' : 's'}` : 'demo fallback (no stored users)') : 'auth state unknown';
      const enforce = info ? (info.effective_require_api_token ? 'require_api_token on' : 'require_api_token off') : '';
      const who = app.session ? (app.session.demo ? 'demo session' : `server session${app.session.role ? ` (${app.session.role})` : ''}${app.session.token ? '' : ' (token missing)'}`) : 'signed out';
      authMode.textContent = [users, enforce, who].filter(Boolean).join(' · ');
    }
  }

  /* ---------- Channels ---------- */

  function findChannel(id) {
    return app.channels.find((channel) => channel && channel.id === id) || null;
  }

  function stateClass(state) {
    return STATE_CLASSES[state] || 'waiting';
  }

  function chipNodes(workers) {
    const flags = workers && typeof workers === 'object' ? workers : {};
    return WORKER_KINDS.map(([key, label]) => {
      const on = Boolean(flags[key]);
      return el('span', { class: `chip ${on ? 'on' : 'off'}`, title: `${label} worker ${on ? 'running' : 'stopped'}` },
        el('i', { 'aria-hidden': 'true' }), label, ' ', el('b', { text: on ? 'on' : 'off' }));
    });
  }

  function channelListItem(channel) {
    const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
    const selected = channel.id === app.selectedChannel;
    return el('li', {},
      el('button', {
        type: 'button',
        class: `entity-item channel-item${selected ? ' is-selected' : ''}`,
        'data-channel-id': String(channel.id),
        'aria-pressed': selected ? 'true' : 'false',
        title: `View channel #${channel.id}`,
      },
        el('span', { class: 'entity-row' },
          el('span', { class: 'chan-id', text: `#${channel.id}` }),
          el('span', { class: 'entity-name', text: String(channel.name ?? '') }),
          el('span', { class: `badge badge-${stateClass(state)}`, text: state })),
        el('span', { class: 'entity-sub', text: String(channel.source ?? '') }),
        el('span', { class: 'chips' }, ...chipNodes(channel.workers))));
  }

  function renderChannelDetail(channel) {
    const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
    const busy = app.busy.has(channel.id);
    $('detail-name').textContent = String(channel.name ?? '');
    $('detail-id').textContent = `#${channel.id}`;
    $('detail-source').textContent = String(channel.source ?? '');
    const badge = $('detail-state');
    badge.className = `badge badge-${stateClass(state)}`;
    badge.textContent = state;
    $('detail-chips').replaceChildren(...chipNodes(channel.workers));

    const next = NEXT_ACTION[state];
    for (const action of ['start', 'stop', 'complete']) {
      const button = $(`action-${action}`);
      const allowed = next === action;
      button.disabled = busy || !allowed;
      button.title = allowed ? `${capitalize(action)} channel #${channel.id}` : `${capitalize(action)} is not available from ${state}`;
    }
    $('detail-edit').disabled = false;
    $('detail-schedule').disabled = false;

    const msg = $('channel-action-msg');
    const current = app.channelActionMsg;
    if (current && current.id === channel.id && current.text) {
      msg.textContent = current.text;
      msg.className = `form-msg action-msg ${current.kind || ''}`;
    } else {
      msg.textContent = '';
      msg.className = 'form-msg action-msg';
    }
    renderChannelProgramPanel(channel);
    renderChannelPackagesPanel(channel);
    renderChannelCaptioningButton(channel);
    translateScreen('channels');
  }

  function packagesForChannel(channel) {
    const names = String(channel.package || '').split(',').map((part) => part.trim()).filter(Boolean);
    const packages = Array.isArray(app.packages) ? app.packages : [];
    return packages.filter((pkg) => pkg && (pkg.channel_id === channel.id || names.includes(String(pkg.name))));
  }

  function renderChannelPackagesPanel(channel) {
    const list = $('channel-packages-list');
    if (!list) return;
    if (!app.packagesLoaded) {
      list.replaceChildren(el('li', { class: 'kv-muted', text: app.packagesError || 'Packages unavailable.' }));
      return;
    }
    const matches = packagesForChannel(channel);
    if (!matches.length) {
      list.replaceChildren(el('li', { class: 'kv-muted', text: 'No package assigned to this channel yet. Add one in Configure Channel or assign a channel on the Packages screen.' }));
      return;
    }
    list.replaceChildren(...matches.map((pkg) => el('li', { class: 'package-assign-row' },
      el('span', { class: 'entity-name', text: `#${pkg.id} · ${String(pkg.name ?? '')}` }),
      el('span', { class: 'pill pill-quiet', text: packageTypeLabel(pkg.package_type) }),
      el('button', {
        class: 'btn btn-sm',
        type: 'button',
        title: 'Preview the output of this package.',
        onclick: () => openPackagePreview(pkg),
      }, 'Preview Package'))));
  }

  function renderChannelCaptioningButton(channel) {
    const button = $('channel-captioning-button');
    if (!button) return;
    button.textContent = channel && channel.captioning ? 'Captioning Preview · on' : 'Captioning Preview';
    button.className = channel && channel.captioning ? 'btn btn-captioning-on' : 'btn';
  }

  function renderChannelDialogPackages() {
    const list = $('channel-dialog-packages-list');
    if (!list) return;
    if (!app.channelDialogPackages.length) {
      list.replaceChildren(el('li', { class: 'kv-muted', text: 'No packages attached yet.' }));
      return;
    }
    list.replaceChildren(...app.channelDialogPackages.map((name) => el('li', { class: 'chip-item' },
      el('span', { text: name }),
      el('button', {
        type: 'button',
        title: `Remove package ${name}`,
        'aria-label': `Remove package ${name}`,
        onclick: () => {
          app.channelDialogPackages = app.channelDialogPackages.filter((item) => item !== name);
          renderChannelDialogPackages();
        },
      }, '×'))));
  }

  function populateChannelPackageOptions() {
    const datalist = $('channel-package-options');
    if (!datalist) return;
    datalist.replaceChildren(...(Array.isArray(app.packages) ? app.packages : []).map((pkg) => el('option', { value: String(pkg.name ?? '') }, `#${pkg.id} · ${packageTypeLabel(pkg.package_type)}`)));
  }

  function renderChannelProgramPanel(channel) {
    const kv = $('channel-program-kv');
    if (!kv) return;
    const rows = [
      ['Description', display(channel.description)],
      ['Program', display(channel.program)],
      ['Video Stream', display(channel.video_stream)],
      ['Audio Stream', display(channel.audio_stream)],
      ['Captioning', channel.captioning ? 'enabled' : 'disabled'],
      ['Package', display(channel.package)],
      ['Outputs', display(channel.outputs)],
    ];
    const frag = [];
    for (const [term, value] of rows) {
      frag.push(el('dt', { text: term }), el('dd', {}, el('span', { text: value })));
    }
    kv.replaceChildren(...frag);
  }

  function showChannelEmpty(title, text, withCreateButton) {
    $('channel-detail').hidden = true;
    const empty = $('channel-detail-empty');
    empty.hidden = false;
    const children = [el('strong', { text: title }), text];
    if (withCreateButton) {
      children.push(el('div', { class: 'empty-actions' },
        el('button', { type: 'button', class: 'btn btn-primary btn-sm', onclick: () => openChannelDialog('create') }, 'Configure Channel')));
    }
    empty.replaceChildren(...children);
  }

  function renderChannels(force = false) {
    if (app.channelsLoaded) {
      if (app.channels.length === 0) app.selectedChannel = null;
      else if (app.selectedChannel === null || !findChannel(app.selectedChannel)) app.selectedChannel = app.channels[0].id;
    }
    const busySig = Array.from(app.busy).sort().join(',');
    const sig = JSON.stringify({
      loaded: app.channelsLoaded,
      error: app.channelError,
      selected: app.selectedChannel,
      busy: busySig,
      msg: app.channelActionMsg,
      channels: app.channels,
    });
    if (!force && sig === app.sig.channels) return;
    app.sig.channels = sig;

    $('channel-count').textContent = app.channelsLoaded ? `${app.channels.length} ${app.channels.length === 1 ? 'channel' : 'channels'}` : 'unavailable';
    $('nav-channel-count').textContent = app.channelsLoaded ? String(app.channels.length) : '–';

    const list = $('channel-list');
    const listEmpty = $('channel-list-empty');

    if (!app.channelsLoaded) {
      listEmpty.hidden = true;
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Channels unavailable — ${app.channelError || 'the service did not answer.'}`));
      showChannelEmpty('Channels unavailable', app.channelError || 'The service did not answer. Retrying every 1.5 s.', false);
      return;
    }
    if (app.channels.length === 0) {
      list.replaceChildren();
      listEmpty.hidden = false;
      showChannelEmpty('No channels yet', 'Use Configure Channel to create the first channel. Name, Source and optional metadata are stored through /api/channels.', true);
      return;
    }

    listEmpty.hidden = true;
    list.replaceChildren(...app.channels.map((channel) => channelListItem(channel)));
    const selected = findChannel(app.selectedChannel);
    if (!selected) {
      showChannelEmpty('No channel selected', 'Select a channel from the list or configure a new channel to begin.', true);
      return;
    }
    $('channel-detail-empty').hidden = true;
    $('channel-detail').hidden = false;
    renderChannelDetail(selected);
  }

  function selectChannel(id) {
    if (!Number.isInteger(id) || app.selectedChannel === id) return;
    app.selectedChannel = id;
    app.channelActionMsg = null;
    renderChannels(true);
  }

  async function channelAction(id, action) {
    if (!Number.isInteger(id) || app.busy.has(id)) return;
    const channel = findChannel(id);
    if (!channel) return;
    app.busy.add(id);
    app.channelActionMsg = { id, text: `${capitalize(action)} requested…`, kind: '' };
    renderChannels(true);
    try {
      const reply = await fetchJson(`/api/channels/${id}/${action}`, { method: 'POST' });
      const state = reply && reply.state ? reply.state : 'updated';
      app.channelActionMsg = { id, text: `Channel #${id}: ${action} → ${state}`, kind: 'ok' };
      toast(`Channel #${id}: ${action} → ${state}`, 'ok');
    } catch (err) {
      app.channelActionMsg = { id, text: `Channel #${id}: ${action} failed — ${err.message}`, kind: 'bad' };
      toast(`Channel #${id}: ${action} failed — ${err.message}`, 'error');
    } finally {
      app.busy.delete(id);
      await refreshAll();
    }
  }

  function selectChannelTab(name) {
    for (const tab of document.querySelectorAll('[data-channel-tab]')) {
      const active = tab.dataset.channelTab === name;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', active ? 'true' : 'false');
      tab.tabIndex = active ? 0 : -1;
    }
    for (const panel of document.querySelectorAll('[data-channel-panel]')) {
      panel.hidden = panel.dataset.channelPanel !== name;
    }
  }

  function updateChannelDialogOutputs() {
    const note = $('channel-dialog-outputs-note');
    if (note) {
      if (app.outputsLoaded && app.outputs) {
        const o = app.outputs;
        note.textContent = `Output package (live from GET /api/outputs/config): mode ${display(o.mode)}, bucket ${display(o.bucket)}, endpoint ${display(o.endpoint)}.`;
      } else {
        note.textContent = 'Output package details are read from GET /api/outputs/config.';
      }
    }
    const kv = $('channel-package-kv');
    if (!kv) return;
    if (app.outputsLoaded && app.outputs) {
      const o = app.outputs;
      kv.replaceChildren(
        el('dt', { text: 'Mode' }),
        el('dd', {}, el('span', { class: `badge ${o.mode === 'deploy' ? 'badge-complete' : 'badge-queued'}`, text: display(o.mode) })),
        el('dt', { text: 'Bucket' }),
        el('dd', {}, el('code', { text: display(o.bucket) })),
        el('dt', { text: 'Endpoint' }),
        el('dd', {}, el('code', { text: display(o.endpoint) })),
        el('dt', { text: 'Secret key' }),
        el('dd', {}, el('span', { class: 'kv-ok', text: typeof o.secret_key === 'string' && o.secret_key ? 'configured (hidden)' : 'missing' })),
      );
    } else {
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Output configuration unavailable.'));
    }
  }

  function populateProgramSelect(selectedValue) {
    const select = $('channel-dialog-program');
    if (!select) return;
    const options = [el('option', { value: '' }, 'None')];
    const names = new Set();
    for (const program of app.programs) {
      if (!program || typeof program.name !== 'string') continue;
      names.add(program.name);
      options.push(el('option', { value: program.name }, program.name));
    }
    if (selectedValue && !names.has(selectedValue)) {
      options.push(el('option', { value: selectedValue }, selectedValue));
    }
    select.replaceChildren(...options);
    select.value = selectedValue || '';
  }

  function openChannelDialog(mode, channel) {
    closeMenus();
    const editing = mode === 'edit' && channel;
    app.channelDialogMode = editing ? 'edit' : 'create';
    app.channelDialogId = editing ? channel.id : null;
    const name = $('channel-dialog-name');
    const source = $('channel-dialog-source');
    const description = $('channel-dialog-description');
    const video = $('channel-dialog-video');
    const audio = $('channel-dialog-audio');
    const captioning = $('channel-dialog-captioning');
    const pkg = $('channel-dialog-package');
    const outputs = $('channel-dialog-outputs');
    const save = $('channel-dialog-save');
    const note = $('channel-dialog-note');
    $('channel-dialog-msg').textContent = '';
    $('channel-dialog-msg').className = 'form-msg bad';
    if (editing) {
      name.value = String(channel.name ?? '');
      source.value = String(channel.source ?? '');
      description.value = String(channel.description ?? '');
      video.value = String(channel.video_stream ?? '');
      audio.value = String(channel.audio_stream ?? '');
      captioning.checked = Boolean(channel.captioning);
      pkg.value = '';
      outputs.value = String(channel.outputs ?? '');
      app.channelDialogPackages = String(channel.package ?? '').split(',').map((part) => part.trim()).filter(Boolean);
      note.textContent = `Edit channel #${channel.id}. Changes are saved with PUT /api/channels/${channel.id}.`;
    } else {
      name.value = '';
      source.value = '';
      description.value = '';
      video.value = '';
      audio.value = '';
      captioning.checked = false;
      pkg.value = app.packagesLoaded && app.packages.length ? String(app.packages[0].name ?? '') : '';
      outputs.value = app.outputsLoaded && app.outputs && typeof app.outputs.endpoint === 'string' ? app.outputs.endpoint : '';
      app.channelDialogPackages = [];
      note.textContent = 'Create a channel. Name and Source are required; optional metadata is stored through POST /api/channels.';
    }
    populateChannelPackageOptions();
    renderChannelDialogPackages();
    populateProgramSelect(editing ? String(channel.program ?? '') : '');
    name.disabled = false;
    source.disabled = false;
    save.disabled = false;
    updateChannelDialogOutputs();
    openDialog('dialog-channel');
    name.focus();
  }

  async function handleChannelDialogSubmit(event) {
    event.preventDefault();
    const nameInput = $('channel-dialog-name');
    const sourceInput = $('channel-dialog-source');
    const msg = $('channel-dialog-msg');
    const save = $('channel-dialog-save');
    const name = nameInput.value.trim();
    const source = sourceInput.value.trim();
    msg.textContent = '';
    if (!name || !source) {
      msg.textContent = !name && !source ? 'Name and source are both required.' : (!name ? 'Name is required.' : 'Source is required.');
      (name ? sourceInput : nameInput).focus();
      return;
    }
    const pendingPackage = $('channel-dialog-package').value.trim();
    const bundle = app.channelDialogPackages.slice();
    if (pendingPackage && !bundle.includes(pendingPackage)) bundle.push(pendingPackage);
    const payload = {
      name,
      source,
      description: $('channel-dialog-description').value.trim(),
      program: $('channel-dialog-program').value,
      video_stream: $('channel-dialog-video').value.trim(),
      audio_stream: $('channel-dialog-audio').value.trim(),
      captioning: $('channel-dialog-captioning').checked,
      package: bundle.join(', '),
      outputs: $('channel-dialog-outputs').value.trim(),
    };
    const editing = app.channelDialogMode === 'edit' && Number.isInteger(app.channelDialogId);
    save.disabled = true;
    const label = save.textContent;
    save.textContent = 'Saving…';
    try {
      const reply = editing
        ? await fetchJson(`/api/channels/${app.channelDialogId}`, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/channels', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const channel = reply && reply.channel ? reply.channel : null;
      const id = editing ? app.channelDialogId : (reply && Number.isInteger(reply.id) ? reply.id : null);
      if (Number.isInteger(id)) {
        app.selectedChannel = id;
        app.channelActionMsg = null;
      }
      closeDialog('dialog-channel');
      toast(editing ? `Channel #${id} updated.` : `Channel #${id} created in ${channel && channel.state ? channel.state : 'Waiting'}.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `${editing ? 'Update' : 'Create'} failed: ${err.message}`;
      toast(`${editing ? 'Update' : 'Create'} channel failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
      save.textContent = label;
    }
  }

  /* ---------- Sources ---------- */

  function configObject(value) {
    return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  }

  function sourceTrackList(source, key) {
    const config = configObject(source.config);
    const list = config[key];
    return Array.isArray(list) ? list.filter((item) => typeof item === 'string' && item.trim() !== '') : [];
  }

  function renderSources(force = false) {
    if (app.sourcesLoaded) {
      if (app.sources.length === 0) app.selectedSource = null;
      else if (app.selectedSource === null || !app.sources.some((source) => source && source.id === app.selectedSource)) {
        app.selectedSource = app.sources[0].id;
      }
    }
    const sig = JSON.stringify({
      loaded: app.sourcesLoaded,
      error: app.sourcesError,
      sources: app.sources,
      selected: app.selectedSource,
      editing: app.editingSource,
    });
    if (!force && sig === app.sig.sources) return;
    app.sig.sources = sig;

    const list = $('source-list');
    const empty = $('source-list-empty');
    const listWrapEmpty = !app.sourcesLoaded || app.sources.length === 0;
    if (!app.sourcesLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Sources unavailable — ${app.sourcesError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.sources.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.sources.map((source) => {
        const selected = source.id === app.selectedSource;
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${selected ? ' is-selected' : ''}`,
            'data-source-id': String(source.id),
            'aria-pressed': selected ? 'true' : 'false',
            title: `View source #${source.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${source.id}` }),
              el('span', { class: 'entity-name', text: String(source.name ?? '') }),
              el('span', { class: 'badge badge-queued', text: String(source.kind ?? '') })),
            el('span', { class: 'entity-sub', text: String(source.url || 'no URL') })));
      }));
    }
    const pill = $('sources-pill');
    if (pill) pill.textContent = !app.sourcesLoaded ? 'unavailable' : `Live · ${app.sources.length} source${app.sources.length === 1 ? '' : 's'}`;

    const selected = app.sources.find((source) => source && source.id === app.selectedSource) || null;
    $('source-detail-empty').hidden = Boolean(selected);
    $('source-detail').hidden = !selected;
    if (!selected) {
      if (app.sourcesLoaded && app.sources.length === 0) {
        $('source-detail-empty').replaceChildren(
          el('strong', { text: 'No sources yet' }),
          'Add a source with the Configure Source form on the left. Supported kinds: SDI, TS, RTMP, SRT, NDI, ST2110.',
        );
      } else {
        $('source-detail-empty').replaceChildren(
          el('strong', { text: 'No source selected' }),
          'Select a source from the list or add a new one.',
        );
      }
      return;
    }
    renderSourceDetail(selected);
    if (listWrapEmpty) {
      /* keep empty-state layout deterministic */
    }
  }

  function renderSourceDetail(source) {
    $('source-detail-name').textContent = String(source.name ?? '');
    const kind = String(source.kind ?? '');
    const url = String(source.url ?? '');
    $('source-detail-sub').textContent = `#${source.id} · ${kind} · ${url || 'no URL'}`;
    $('source-preview-text').textContent = `${kind}${url ? ' · ' + url : ''}`;
    $('source-preview-note').textContent = `Preview reflects source #${source.id} (${String(source.name ?? '')}); live media capture is not part of this build.`;

    const config = configObject(source.config);
    const audio = sourceTrackList(source, 'audio_tracks');
    const text = sourceTrackList(source, 'text_tracks');
    const configKeys = Object.keys(config);
    const stats = [
      ['ID', String(source.id)],
      ['Kind', kind],
      ['URL', url || '—'],
      ['Config keys', configKeys.length ? configKeys.join(', ') : 'none'],
      ['Audio tracks', String(audio.length)],
      ['Text tracks', String(text.length)],
    ];
    const frag = [];
    for (const [term, value] of stats) frag.push(el('dt', { text: term }), el('dd', {}, el('code', { text: value })));
    $('source-stats-kv').replaceChildren(...frag);

    const renderTracks = (listId, items, key) => {
      const list = $(listId);
      if (!items.length) {
        list.replaceChildren(el('li', { class: 'kv-muted', text: 'No tracks configured.' }));
        return;
      }
      list.replaceChildren(...items.map((label, index) => el('li', {},
        el('span', { text: label }),
        ' ',
        el('button', {
          class: 'btn btn-sm',
          type: 'button',
          title: `Remove ${key === 'audio_tracks' ? 'audio' : 'text'} track`,
          onclick: () => removeSourceTrack(key, index),
        }, 'Remove'))));
    };
    renderTracks('source-audio-list', audio, 'audio_tracks');
    renderTracks('source-text-list', text, 'text_tracks');
  }

  function selectSource(id) {
    if (!Number.isInteger(id) || app.selectedSource === id) return;
    app.selectedSource = id;
    renderSources(true);
  }

  function resetSourceForm() {
    app.editingSource = null;
    $('source-form-title').textContent = 'Configure Source';
    $('source-name').value = '';
    $('source-kind').value = 'SDI';
    $('source-url').value = '';
    $('source-config').value = '';
    $('source-save').textContent = 'Add Source';
    $('source-cancel').hidden = true;
    $('source-form-msg').textContent = '';
    $('source-form-msg').className = 'form-msg';
  }

  function startNewSource() {
    resetSourceForm();
    $('source-name').focus();
  }

  function startEditSource(source) {
    if (!source) return;
    app.editingSource = source.id;
    $('source-form-title').textContent = `Configure Source · Edit #${source.id}`;
    $('source-name').value = String(source.name ?? '');
    $('source-kind').value = String(source.kind ?? 'SDI');
    $('source-url').value = String(source.url ?? '');
    let configText = '{}';
    try {
      configText = JSON.stringify(source.config && typeof source.config === 'object' ? source.config : {}, null, 2);
    } catch (_) {
      configText = '{}';
    }
    $('source-config').value = configText;
    $('source-save').textContent = 'Save Source';
    $('source-cancel').hidden = false;
    $('source-form-msg').textContent = '';
    $('source-form-msg').className = 'form-msg';
    $('source-name').focus();
  }

  async function handleSourceSubmit(event) {
    event.preventDefault();
    const msg = $('source-form-msg');
    msg.className = 'form-msg';
    const name = $('source-name').value.trim();
    const kind = $('source-kind').value;
    const url = $('source-url').value.trim();
    const configText = $('source-config').value.trim();
    if (!name) {
      msg.textContent = 'Source name is required.';
      msg.className = 'form-msg bad';
      $('source-name').focus();
      return;
    }
    let config = {};
    if (configText) {
      try {
        config = JSON.parse(configText);
      } catch (err) {
        msg.textContent = `Config must be valid JSON: ${err.message}`;
        msg.className = 'form-msg bad';
        return;
      }
      if (!config || typeof config !== 'object' || Array.isArray(config)) {
        msg.textContent = 'Config must be a JSON object.';
        msg.className = 'form-msg bad';
        return;
      }
    }
    const editing = Number.isInteger(app.editingSource);
    const payload = { name, kind, url, config };
    const save = $('source-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/sources/${app.editingSource}`, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/sources', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const id = reply && reply.source ? reply.source.id : app.editingSource;
      if (Number.isInteger(id)) app.selectedSource = id;
      resetSourceForm();
      toast(editing ? `Source #${id} updated.` : `Source #${id} added.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Source save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function deleteSelectedSource() {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    try {
      await fetchJson(`/api/sources/${source.id}`, { method: 'DELETE' });
      if (app.editingSource === source.id) resetSourceForm();
      app.selectedSource = null;
      toast(`Source #${source.id} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove source failed — ${err.message}`, 'error');
    }
  }

  async function updateSourceConfig(source, config) {
    await fetchJson(`/api/sources/${source.id}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ config }),
    });
    await refreshAll();
  }

  async function addSourceTrack(key) {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    const inputId = key === 'audio_tracks' ? 'source-audio-input' : 'source-text-input';
    const value = $(inputId).value.trim();
    if (!value) {
      toast('Enter a track label first.', 'error');
      return;
    }
    const config = cloneJson(configObject(source.config));
    const existing = Array.isArray(config[key]) ? config[key] : [];
    existing.push(value);
    config[key] = existing;
    try {
      await updateSourceConfig(source, config);
      $(inputId).value = '';
      toast(`Track “${value}” added to source #${source.id}.`, 'ok');
    } catch (err) {
      toast(`Add track failed — ${err.message}`, 'error');
    }
  }

  async function removeSourceTrack(key, index) {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    const config = cloneJson(configObject(source.config));
    if (!Array.isArray(config[key])) return;
    config[key].splice(index, 1);
    try {
      await updateSourceConfig(source, config);
      toast('Track removed.', 'ok');
    } catch (err) {
      toast(`Remove track failed — ${err.message}`, 'error');
    }
  }

  function showSourceStatistics() {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    const config = configObject(source.config);
    const keys = Object.keys(config);
    const audio = sourceTrackList(source, 'audio_tracks').length;
    const text = sourceTrackList(source, 'text_tracks').length;
    toast(`Source #${source.id} (${source.kind}): ${source.url || 'no URL'}, ${keys.length} config key(s), ${audio} audio track(s), ${text} text track(s).`, 'info');
  }

  /* ---------- Programs ---------- */

  function renditionLabel(rendition, index) {
    if (typeof rendition === 'string') return rendition;
    if (rendition && typeof rendition === 'object') {
      if (typeof rendition.name === 'string' && rendition.name.trim()) return rendition.name;
      return JSON.stringify(rendition);
    }
    return `Rendition ${index + 1}`;
  }

  /* ---------- Programs: nested Program -> Rendition -> Segment -> Material ---------- */

  function defaultCondition(type) {
    return { type: type || 'manual', value: '', offset_ms: 0 };
  }

  function normalizeConditionValue(value) {
    if (!value || typeof value !== 'object' || Array.isArray(value)) return defaultCondition('manual');
    const type = typeof value.type === 'string' && value.type.trim() ? value.type.trim() : 'manual';
    const rawValue = value.value === undefined || value.value === null ? '' : String(value.value);
    const offset = Number(value.offset_ms);
    return { ...value, type, value: rawValue, offset_ms: Number.isFinite(offset) ? offset : 0 };
  }

  function normalizeAudioTrack(track) {
    const t = track && typeof track === 'object' ? track : {};
    const channels = Number(t.channels);
    return {
      ...t,
      name: typeof t.name === 'string' ? t.name : '',
      language: typeof t.language === 'string' ? t.language : '',
      channels: [1, 2, 6, 8].includes(channels) ? channels : (Number.isFinite(channels) && channels >= 1 && channels <= 16 ? channels : 2),
      description: typeof t.description === 'string' ? t.description : '',
    };
  }

  function normalizeMaterial(material, index) {
    const m = material && typeof material === 'object' ? material : {};
    const clampPct = (value, fallback) => {
      const n = Number(value);
      return Number.isFinite(n) ? Math.max(0, Math.min(100, n)) : fallback;
    };
    const opacity = Number(m.opacity);
    const z = Number(m.z);
    return {
      ...m,
      name: typeof m.name === 'string' && m.name.trim() ? m.name : `Material ${index + 1}`,
      kind: ['image', 'video', 'audio', 'text', 'color'].includes(m.kind) ? m.kind : 'image',
      resource: typeof m.resource === 'string' ? m.resource : '',
      label: typeof m.label === 'string' ? m.label : '',
      x: clampPct(m.x, 10),
      y: clampPct(m.y, 10),
      width: Math.max(1, clampPct(m.width, 40)),
      height: Math.max(1, clampPct(m.height, 30)),
      opacity: Number.isFinite(opacity) ? Math.max(0, Math.min(1, opacity)) : 1,
      z: Number.isFinite(z) ? Math.max(0, Math.min(999, Math.round(z))) : index,
    };
  }

  function normalizeSegment(segment, index) {
    const s = segment && typeof segment === 'object' ? segment : {};
    return {
      ...s,
      name: typeof s.name === 'string' && s.name.trim() ? s.name : `Segment ${index + 1}`,
      start_condition: normalizeConditionValue(s.start_condition),
      end_condition: normalizeConditionValue(s.end_condition),
      materials: Array.isArray(s.materials) ? s.materials.map((m, i) => normalizeMaterial(m, i)) : [],
    };
  }

  function normalizeRendition(rendition, index) {
    const baseName = renditionLabel(rendition, index);
    if (rendition && typeof rendition === 'object' && !Array.isArray(rendition)) {
      return {
        ...rendition,
        name: typeof rendition.name === 'string' && rendition.name.trim() ? rendition.name : baseName,
        audio_tracks: Array.isArray(rendition.audio_tracks) ? rendition.audio_tracks.map(normalizeAudioTrack) : [],
        segments: Array.isArray(rendition.segments) ? rendition.segments.map((s, i) => normalizeSegment(s, i)) : [],
      };
    }
    return {
      name: baseName,
      audio_tracks: [],
      segments: [{
        name: 'Primary Segment',
        start_condition: defaultCondition('manual'),
        end_condition: defaultCondition('manual'),
        materials: [],
      }],
    };
  }

  /** Deep, normalized copy of a program's rendition tree used for editing + saving. */
  function structuredRenditions(program) {
    const list = program && Array.isArray(program.renditions) ? program.renditions : [];
    return list.map((r, i) => normalizeRendition(r, i));
  }

  function currentProgram() {
    return app.programs.find((item) => item && item.id === app.selectedProgram) || null;
  }

  function replaceProgramLocal(program) {
    if (!program || !Number.isInteger(program.id)) return;
    const index = app.programs.findIndex((item) => item && item.id === program.id);
    if (index >= 0) app.programs[index] = program;
    app.sig.programs = '';
  }

  function clampDepth(renditions) {
    const depth = app.depth;
    if (!renditions.length) {
      depth.rendition = -1;
      depth.segment = -1;
      depth.material = -1;
      return;
    }
    depth.rendition = Math.max(0, Math.min(depth.rendition < 0 ? 0 : depth.rendition, renditions.length - 1));
    const segments = renditions[depth.rendition].segments || [];
    if (!segments.length) {
      depth.segment = -1;
      depth.material = -1;
      return;
    }
    depth.segment = Math.max(0, Math.min(depth.segment < 0 ? 0 : depth.segment, segments.length - 1));
    const materials = segments[depth.segment].materials || [];
    if (!materials.length) {
      depth.material = -1;
      return;
    }
    depth.material = Math.max(0, Math.min(depth.material < 0 ? 0 : depth.material, materials.length - 1));
  }

  function depthSelection(program, renditions) {
    if (!program) return null;
    if (app.depth.programId !== program.id) {
      app.depth = { programId: program.id, rendition: 0, segment: 0, material: 0, guides: true, labels: true };
    }
    clampDepth(renditions);
    return app.depth;
  }

  function conditionSummary(condition) {
    const c = normalizeConditionValue(condition);
    const value = c.value ? `: ${c.value}` : '';
    const offset = c.offset_ms ? ` @${c.offset_ms}ms` : '';
    return `${c.type}${value}${offset}`;
  }

  function treeButton(label, title, onclick, extraClass = '') {
    return el('button', {
      class: `btn btn-sm ${extraClass}`.trim(),
      type: 'button',
      title,
      'aria-label': title,
      onclick,
    }, label);
  }

  async function saveProgramRenditions(program, renditions, okMessage) {
    try {
      const reply = await fetchJson(`/api/programs/${program.id}`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ renditions }),
      });
      if (reply && reply.program) replaceProgramLocal(reply.program);
      if (okMessage) toast(okMessage, 'ok');
      renderPrograms(true);
      refreshAll();
      return reply && reply.program ? reply.program : null;
    } catch (err) {
      toast(`Program update failed — ${err.message}`, 'error');
      renderPrograms(true);
      return null;
    }
  }

  function renderPrograms(force = false) {
    if (app.programsLoaded) {
      if (app.programs.length === 0) app.selectedProgram = null;
      else if (app.selectedProgram === null || !app.programs.some((program) => program && program.id === app.selectedProgram)) {
        app.selectedProgram = app.programs[0].id;
      }
    }
    const selected = app.programs.find((item) => item && item.id === app.selectedProgram) || null;
    const sig = JSON.stringify({
      loaded: app.programsLoaded,
      error: app.programsError,
      programs: app.programs,
      selected: app.selectedProgram,
      depth: app.depth,
    });
    if (!force && sig === app.sig.programs) return;
    app.sig.programs = sig;

    const list = $('program-list');
    const empty = $('program-list-empty');
    if (!app.programsLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Programs unavailable — ${app.programsError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.programs.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.programs.map((program) => {
        const isSelected = program.id === app.selectedProgram;
        const renditions = Array.isArray(program.renditions) ? program.renditions : [];
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${isSelected ? ' is-selected' : ''}`,
            'data-program-id': String(program.id),
            'aria-pressed': isSelected ? 'true' : 'false',
            title: `View program #${program.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${program.id}` }),
              el('span', { class: 'entity-name', text: String(program.name ?? '') }),
              el('span', { class: 'entity-meta', text: `${renditions.length} rendition${renditions.length === 1 ? '' : 's'}` })),
            el('span', { class: 'entity-sub', text: String(program.description || 'no description') })));
      }));
    }
    const pill = $('programs-pill');
    if (pill) pill.textContent = !app.programsLoaded ? 'unavailable' : `Live · ${app.programs.length} program${app.programs.length === 1 ? '' : 's'}`;

    const program = selected;
    $('program-detail-empty').hidden = Boolean(program);
    $('program-detail').hidden = !program;
    if (!program) {
      if (app.programsLoaded && app.programs.length === 0) {
        $('program-detail-empty').replaceChildren(
          el('strong', { text: 'No programs yet' }),
          'Add a program with the Configure Program form on the left. Renditions are stored as an array through /api/programs.',
        );
      } else {
        $('program-detail-empty').replaceChildren(
          el('strong', { text: 'No program selected' }),
          'Select a program from the list or add a new one.',
        );
      }
      return;
    }
    renderProgramDetail(program);
    translateScreen('programs');
  }

  function renderProgramDetail(program) {
    const renditions = structuredRenditions(program);
    const depth = depthSelection(program, renditions);
    $('program-detail-name').textContent = String(program.name ?? '');
    $('program-detail-sub').textContent = `#${program.id} · ${renditions.length} rendition${renditions.length === 1 ? '' : 's'} · nested editing through PUT /api/programs/${program.id}`;
    $('program-description-view').textContent = program.description ? String(program.description) : 'No description configured.';

    renderProgramTree(program, renditions, depth);
    renderSegmentStage(program, renditions, depth);
  }

  function renderProgramTree(program, renditions, depth) {
    const root = $('program-structure');
    const actions = (nodes) => el('div', { class: 'tree-actions' }, ...nodes);
    const nodes = [];

    nodes.push(el('div', { class: 'tree-node-head' },
      el('span', { class: 'tree-node-title', text: `Program: ${String(program.name ?? '')}` }),
      actions([
        treeButton('+ Segment', 'Add a segment to the selected rendition.', () => {
          if (depth.rendition < 0) { toast('Add a rendition first.', 'error'); return; }
          openSegmentDialog(program, depth.rendition, null);
        }, 'btn-primary'),
      ])));

    if (!renditions.length) {
      nodes.push(el('p', { class: 'tree-empty', text: 'No renditions yet. Use Add Rendition to create one with audio tracks and segments.' }));
      root.replaceChildren(...nodes);
      return;
    }

    const renditionNodes = renditions.map((rendition, ri) => {
      const selectedR = ri === depth.rendition;
      const head = el('div', { class: 'tree-node-head' },
        el('button', {
          class: 'tree-node-title is-button',
          type: 'button',
          title: `Select rendition ${rendition.name}`,
          onclick: () => selectDepth(ri, 0, 0),
        }, `Rendition: ${rendition.name}`),
        actions([
          treeButton('+ Segment', `Add a segment to rendition ${rendition.name}.`, () => openSegmentDialog(program, ri, null)),
          treeButton('↑', 'Move rendition up.', () => moveRendition(program, ri, -1)),
          treeButton('↓', 'Move rendition down.', () => moveRendition(program, ri, 1)),
          treeButton('Edit', 'Edit Rendition', () => openRenditionDialog(program, ri)),
          treeButton('Copy', 'Copy Rendition', () => copyRendition(program, ri)),
          treeButton('Remove', 'Remove Rendition', () => removeRendition(program, ri), 'btn-danger'),
        ]));
      const node = el('div', { class: `tree-node tree-rendition${selectedR ? ' is-selected' : ''}` },
        head,
        el('p', {
          class: 'tree-node-sub',
          text: `${rendition.audio_tracks.length} audio track${rendition.audio_tracks.length === 1 ? '' : 's'} · ${rendition.segments.length} segment${rendition.segments.length === 1 ? '' : 's'}`,
        }));

      if (selectedR) {
        const children = [];
        if (rendition.audio_tracks.length) {
          children.push(el('p', {
            class: 'tree-node-sub',
            text: `Audio tracks: ${rendition.audio_tracks.map((track) => `${track.name || 'Track'} (${track.language || 'und'}, ${track.channels}ch)`).join(' · ')}`,
          }));
        }
        if (!rendition.segments.length) {
          children.push(el('p', { class: 'tree-empty', text: 'No segments in this rendition. Use + Segment to add one.' }));
        }
        for (const [si, segment] of rendition.segments.entries()) {
          const selectedS = si === depth.segment;
          const segNode = el('div', { class: `tree-node tree-segment${selectedS ? ' is-selected' : ''}` },
            el('div', { class: 'tree-node-head' },
              el('button', {
                class: 'tree-node-title is-button',
                type: 'button',
                title: `Select segment ${segment.name}`,
                onclick: () => selectDepth(ri, si, 0),
              }, `Segment: ${segment.name}${segment.active ? ' · active' : ''}`),
              actions([
                treeButton('+ Material', 'Add a new material.', () => openMaterialDialog(program, ri, si, null, 'image')),
                treeButton('↑', 'Move segment up.', () => moveSegment(program, ri, si, -1)),
                treeButton('↓', 'Move segment down.', () => moveSegment(program, ri, si, 1)),
                treeButton('Edit', 'Edit Segment', () => openSegmentDialog(program, ri, si)),
                treeButton('Remove', 'Remove Segment', () => removeSegment(program, ri, si), 'btn-danger'),
              ])),
            el('p', {
              class: 'tree-node-sub',
              text: `start ${conditionSummary(segment.start_condition)} → end ${conditionSummary(segment.end_condition)} · ${segment.materials.length} material${segment.materials.length === 1 ? '' : 's'}`,
            }));
          if (selectedS) {
            const matNodes = [];
            if (!segment.materials.length) {
              matNodes.push(el('p', { class: 'tree-empty', text: 'No materials in this segment. Add one with + Material or the Resource Browser.' }));
            }
            for (const [mi, material] of segment.materials.entries()) {
              const selectedM = mi === depth.material;
              matNodes.push(el('div', { class: `tree-node tree-material${selectedM ? ' is-selected' : ''}` },
                el('div', { class: 'tree-node-head' },
                  el('button', {
                    class: 'tree-node-title is-button',
                    type: 'button',
                    title: `Select material ${material.name}`,
                    onclick: () => selectDepth(ri, si, mi),
                  }, `Material: ${material.name}`),
                  actions([
                    treeButton('↑', 'Move material up.', () => moveMaterial(program, ri, si, mi, -1)),
                    treeButton('↓', 'Move material down.', () => moveMaterial(program, ri, si, mi, 1)),
                    treeButton('Edit', 'Edit Material', () => openMaterialDialog(program, ri, si, mi, material.kind)),
                    treeButton('Duplicate', 'Duplicate this material.', () => duplicateMaterial(program, ri, si, mi)),
                    treeButton('Remove', 'Remove Material', () => removeMaterial(program, ri, si, mi), 'btn-danger'),
                  ])),
                el('p', {
                  class: 'tree-node-sub',
                  text: `${material.kind} · ${material.resource || 'no resource'} · x ${Math.round(material.x)}% y ${Math.round(material.y)}% · ${Math.round(material.width)}×${Math.round(material.height)}%`,
                })));
            }
            segNode.append(el('div', { class: 'tree-children' }, ...matNodes));
          }
          children.push(segNode);
        }
        node.append(el('div', { class: 'tree-children' }, ...children));
      }
      return node;
    });
    nodes.push(el('div', { class: 'tree-children' }, ...renditionNodes));
    root.replaceChildren(...nodes);
  }

  function selectDepth(ri, si, mi) {
    if (app.depth.rendition !== ri) {
      app.depth.rendition = ri;
      app.depth.segment = si;
      app.depth.material = mi;
    } else if (app.depth.segment !== si) {
      app.depth.segment = si;
      app.depth.material = mi;
    } else {
      app.depth.material = mi;
    }
    renderPrograms(true);
  }

  function renderSegmentStage(program, renditions, depth) {
    const layers = $('segment-preview-layers');
    const empty = $('segment-preview-empty');
    const guides = $('segment-preview-guides');
    const title = $('segment-detail-title');
    const sub = $('segment-detail-sub');
    const activePill = $('segment-active-pill');
    const conditionPill = $('segment-condition-pill');
    const materialsList = $('program-materials-list');
    const stage = $('segment-preview-stage');
    const rend = depth.rendition >= 0 ? renditions[depth.rendition] : null;
    const seg = rend && depth.segment >= 0 ? rend.segments[depth.segment] : null;

    guides.classList.toggle('is-off', !depth.guides);
    stage.classList.toggle('layer-labels-off', !depth.labels);
    $('preview-guides-toggle').setAttribute('aria-pressed', depth.guides ? 'true' : 'false');
    $('preview-labels-toggle').setAttribute('aria-pressed', depth.labels ? 'true' : 'false');
    for (const id of ['segment-active-button', 'segment-conditions-button', 'segment-edit-button', 'segment-remove-button', 'segment-material-add', 'segment-material-browse']) {
      $(id).disabled = !seg;
    }

    if (!rend) {
      title.textContent = 'No rendition selected';
      sub.textContent = 'Use Add Rendition to create a rendition; its segments and materials appear here.';
      activePill.textContent = 'no segment';
      activePill.className = 'pill pill-quiet';
      conditionPill.textContent = 'conditions: —';
      layers.replaceChildren();
      empty.hidden = false;
      empty.textContent = 'No rendition yet. Add a rendition to start building segments.';
      materialsList.replaceChildren(el('li', { class: 'kv-muted', text: 'No rendition selected.' }));
      return;
    }
    if (!seg) {
      title.textContent = `Rendition: ${rend.name}`;
      sub.textContent = 'This rendition has no segments yet. Use + Segment in the tree to add one.';
      activePill.textContent = 'no segment';
      activePill.className = 'pill pill-quiet';
      conditionPill.textContent = 'conditions: —';
      layers.replaceChildren();
      empty.hidden = false;
      empty.textContent = 'No segment yet in this rendition.';
      materialsList.replaceChildren(el('li', { class: 'kv-muted', text: 'No segment selected.' }));
      return;
    }

    title.textContent = `Rendition: ${rend.name} › Segment: ${seg.name}`;
    sub.textContent = `Start: ${conditionSummary(seg.start_condition)} · End: ${conditionSummary(seg.end_condition)} · ${seg.materials.length} material${seg.materials.length === 1 ? '' : 's'}`;
    activePill.textContent = seg.active ? 'active segment' : 'inactive';
    activePill.className = `pill ${seg.active ? 'pill-ok' : 'pill-quiet'}`;
    conditionPill.textContent = `start ${normalizeConditionValue(seg.start_condition).type} / end ${normalizeConditionValue(seg.end_condition).type}`;

    empty.hidden = seg.materials.length > 0;
    if (!seg.materials.length) empty.textContent = 'No materials in this segment. Use + Material to add an image, video, audio, text or color layer.';

    layers.replaceChildren(...seg.materials.map((material, mi) => {
      const selected = mi === depth.material;
      const label = material.label || material.name;
      const layer = el('div', {
        class: `layer layer-kind-${material.kind}${selected ? ' is-selected' : ''}`,
        'data-material-index': String(mi),
        title: `${material.name} (${material.kind})`,
      },
        el('span', { class: 'layer-label', text: label }),
        el('span', { class: 'layer-resize', title: 'Drag to resize this layer.' }));
      layer.style.left = `${material.x}%`;
      layer.style.top = `${material.y}%`;
      layer.style.width = `${material.width}%`;
      layer.style.height = `${material.height}%`;
      layer.style.opacity = String(material.opacity);
      layer.style.zIndex = String(10 + (Number(material.z) || 0));
      if (material.kind === 'text') layer.style.background = material.resource && /^#[0-9a-fA-F]{3,8}$/.test(material.resource) ? material.resource : 'rgba(15, 23, 35, 0.86)';
      else if (material.kind === 'color' && material.resource && /^#[0-9a-fA-F]{3,8}$/.test(material.resource)) layer.style.backgroundColor = material.resource;
      attachLayerDrag(layer, layer.querySelector('.layer-resize'), program, seg, mi, depth);
      return layer;
    }));

    if (!seg.materials.length) {
      materialsList.replaceChildren(el('li', { class: 'kv-muted', text: 'No materials yet. Use + Material or Resource Browser.' }));
    } else {
      materialsList.replaceChildren(...seg.materials.map((material, mi) => {
        const selected = mi === depth.material;
        return el('li', { class: `material-row${selected ? ' is-selected' : ''}` },
          el('button', {
            type: 'button',
            class: 'icon-btn',
            title: `Select ${material.name}`,
            onclick: () => selectDepth(depth.rendition, depth.segment, mi),
          }, '◎'),
          el('div', { class: 'material-main' },
            el('strong', { text: material.name }),
            el('span', { class: 'entity-sub', text: `${material.kind} · ${material.resource || 'no resource'} · x ${Math.round(material.x)}% y ${Math.round(material.y)}% · ${Math.round(material.width)}×${Math.round(material.height)}% · z ${material.z}` })),
          el('div', { class: 'material-actions' },
            treeButton('↑', 'Move material up.', () => moveMaterial(program, depth.rendition, depth.segment, mi, -1)),
            treeButton('↓', 'Move material down.', () => moveMaterial(program, depth.rendition, depth.segment, mi, 1)),
            treeButton('Edit', 'Edit Material', () => openMaterialDialog(program, depth.rendition, depth.segment, mi, material.kind)),
            treeButton('Duplicate', 'Duplicate this material.', () => duplicateMaterial(program, depth.rendition, depth.segment, mi)),
            treeButton('Remove', 'Remove Material', () => removeMaterial(program, depth.rendition, depth.segment, mi), 'btn-danger')));
      }));
    }
  }

  /**
   * Drag a preview layer to move it (or its corner handle to resize). Geometry
   * is clamped to the 16:9 stage; pointer-up persists through PUT /api/programs.
   */
  function attachLayerDrag(layer, handle, program, seg, mi, depth) {
    const begin = (event, mode) => {
      if (event.button !== undefined && event.button !== 0) return;
      event.preventDefault();
      event.stopPropagation();
      const stage = $('segment-preview-stage');
      const rect = stage.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      const material = seg.materials[mi];
      if (!material) return;
      const startX = event.clientX;
      const startY = event.clientY;
      const orig = { x: material.x, y: material.y, width: material.width, height: material.height };
      let moved = false;
      const target = mode === 'resize' ? handle : layer;
      const onMove = (ev) => {
        const dxPct = ((ev.clientX - startX) / rect.width) * 100;
        const dyPct = ((ev.clientY - startY) / rect.height) * 100;
        if (Math.abs(ev.clientX - startX) + Math.abs(ev.clientY - startY) > 2) moved = true;
        if (mode === 'resize') {
          material.width = Math.max(4, Math.min(100 - orig.x, orig.width + dxPct));
          material.height = Math.max(4, Math.min(100 - orig.y, orig.height + dyPct));
          layer.style.width = `${material.width}%`;
          layer.style.height = `${material.height}%`;
        } else {
          material.x = Math.max(0, Math.min(100 - orig.width, orig.x + dxPct));
          material.y = Math.max(0, Math.min(100 - orig.height, orig.y + dyPct));
          layer.style.left = `${material.x}%`;
          layer.style.top = `${material.y}%`;
        }
      };
      const onUp = async () => {
        target.removeEventListener('pointermove', onMove);
        target.removeEventListener('pointerup', onUp);
        target.removeEventListener('pointercancel', onUp);
        app.depth.material = mi;
        if (!moved) {
          renderPrograms(true);
          return;
        }
        const rounded = {
          ...material,
          x: Math.round(material.x * 10) / 10,
          y: Math.round(material.y * 10) / 10,
          width: Math.round(material.width * 10) / 10,
          height: Math.round(material.height * 10) / 10,
        };
        const renditions = structuredRenditions(program);
        const targetSeg = renditions[depth.rendition] && renditions[depth.rendition].segments[depth.segment];
        if (targetSeg && targetSeg.materials[mi]) {
          targetSeg.materials[mi] = { ...targetSeg.materials[mi], ...rounded };
          await saveProgramRenditions(program, renditions, `${rounded.name} geometry saved.`);
        } else {
          renderPrograms(true);
        }
      };
      try { target.setPointerCapture(event.pointerId); } catch (_) { /* optional */ }
      target.addEventListener('pointermove', onMove);
      target.addEventListener('pointerup', onUp);
      target.addEventListener('pointercancel', onUp);
    };
    layer.addEventListener('pointerdown', (event) => begin(event, 'move'));
    if (handle) handle.addEventListener('pointerdown', (event) => begin(event, 'resize'));
  }

  function selectProgram(id) {
    if (!Number.isInteger(id) || app.selectedProgram === id) return;
    app.selectedProgram = id;
    renderPrograms(true);
  }

  function resetProgramForm() {
    app.editingProgram = null;
    $('program-form-title').textContent = 'Configure Program';
    $('program-name').value = '';
    $('program-description').value = '';
    $('program-renditions').value = '';
    $('program-save').textContent = 'Add Program';
    $('program-cancel').hidden = true;
    $('program-form-msg').textContent = '';
    $('program-form-msg').className = 'form-msg';
  }

  function startNewProgram() {
    resetProgramForm();
    $('program-name').focus();
  }

  function startEditProgram(program) {
    if (!program) return;
    app.editingProgram = program.id;
    $('program-form-title').textContent = `Configure Program · Edit #${program.id}`;
    $('program-name').value = String(program.name ?? '');
    $('program-description').value = String(program.description ?? '');
    const renditions = Array.isArray(program.renditions) ? program.renditions : [];
    $('program-renditions').value = renditions.every((item) => typeof item === 'string')
      ? renditions.join(', ')
      : JSON.stringify(renditions);
    $('program-save').textContent = 'Save Program';
    $('program-cancel').hidden = false;
    $('program-form-msg').textContent = '';
    $('program-form-msg').className = 'form-msg';
    $('program-name').focus();
  }

  async function handleProgramSubmit(event) {
    event.preventDefault();
    const msg = $('program-form-msg');
    msg.className = 'form-msg';
    const name = $('program-name').value.trim();
    const description = $('program-description').value.trim();
    const renditionsText = $('program-renditions').value.trim();
    if (!name) {
      msg.textContent = 'Program name is required.';
      msg.className = 'form-msg bad';
      $('program-name').focus();
      return;
    }
    let renditions = [];
    if (renditionsText) {
      if (renditionsText.startsWith('[')) {
        try {
          const parsed = JSON.parse(renditionsText);
          if (!Array.isArray(parsed)) throw new Error('not an array');
          renditions = parsed;
        } catch (err) {
          msg.textContent = `Renditions JSON is invalid: ${err.message}`;
          msg.className = 'form-msg bad';
          $('program-renditions').focus();
          return;
        }
      } else {
        renditions = renditionsText.split(',').map((part) => part.trim()).filter(Boolean);
      }
    }
    const editing = Number.isInteger(app.editingProgram);
    const payload = { name, description, renditions };
    const save = $('program-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/programs/${app.editingProgram}`, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/programs', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const id = reply && reply.program ? reply.program.id : app.editingProgram;
      if (Number.isInteger(id)) app.selectedProgram = id;
      if (reply && reply.program) replaceProgramLocal(reply.program);
      resetProgramForm();
      toast(editing ? `Program #${id} updated.` : `Program #${id} added.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Program save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function deleteSelectedProgram() {
    const program = app.programs.find((item) => item && item.id === app.selectedProgram);
    if (!program) return;
    try {
      await fetchJson(`/api/programs/${program.id}`, { method: 'DELETE' });
      if (app.editingProgram === program.id) resetProgramForm();
      app.selectedProgram = null;
      app.sig.programs = '';
      toast(`Program #${program.id} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove program failed — ${err.message}`, 'error');
    }
  }

  async function copySelectedProgram() {
    const program = currentProgram();
    if (!program) return;
    try {
      const reply = await fetchJson(`/api/programs/${program.id}/copy`, { method: 'POST' });
      if (reply && Number.isInteger(reply.id)) app.selectedProgram = reply.id;
      if (reply && reply.program) replaceProgramLocal(reply.program);
      app.sig.programs = '';
      toast(`Program #${program.id} copied to #${reply && reply.id}.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Copy program failed — ${err.message}`, 'error');
    }
  }

  /* ---------- Program depth actions ---------- */

  function openRenditionDialog(program, ri) {
    if (!program) return;
    const renditions = structuredRenditions(program);
    const existing = ri !== null && renditions[ri] ? renditions[ri] : null;
    app.editingRendition = { programId: program.id, index: ri, preset: null };
    $('dialog-rendition-title').textContent = existing ? 'Edit Rendition' : 'Configure Rendition';
    $('rendition-name').value = existing ? existing.name : '';
    $('rendition-note').textContent = existing
      ? 'Update the rendition name and audio tracks. Audio tracks are saved with PUT /api/programs/{id}/renditions/{ri}/audio-tracks.'
      : 'Add a rendition with a name and audio tracks. It is saved through PUT /api/programs/{id}.';
    $('rendition-msg').textContent = '';
    $('rendition-msg').className = 'form-msg bad';
    $('rendition-audio-tracks').replaceChildren();
    const tracks = existing ? existing.audio_tracks : [];
    for (const track of tracks) addAudioTrackRow(track);
    if (!tracks.length) addAudioTrackRow({ name: 'Rendition audio track 1', language: 'en', channels: 2, description: '' });
    openDialog('dialog-rendition');
    translateTree($('dialog-rendition'));
    $('rendition-name').focus();
  }

  function addAudioTrackRow(track) {
    const t = normalizeAudioTrack(track || {});
    const row = el('div', { class: 'audio-track-row' },
      el('div', { class: 'field' },
        el('label', { text: 'Track name' }),
        el('input', { type: 'text', class: 'audio-track-name', value: t.name, placeholder: 'Track name', maxlength: '120' })),
      el('div', { class: 'field' },
        el('label', { text: 'Language' }),
        el('input', { type: 'text', class: 'audio-track-language', value: t.language, placeholder: 'en', maxlength: '35' })),
      el('div', { class: 'field' },
        el('label', { text: 'Audio channels' }),
        el('input', { type: 'number', class: 'audio-track-channels', value: String(t.channels), min: '1', max: '16', step: '1' })),
      el('div', { class: 'field' },
        el('label', { text: 'Description' }),
        el('input', { type: 'text', class: 'audio-track-description', value: t.description, placeholder: 'Optional description', maxlength: '200' })),
      el('button', {
        class: 'btn btn-sm btn-danger',
        type: 'button',
        title: 'Remove this audio track.',
        onclick: () => row.remove(),
      }, 'Remove'));
    $('rendition-audio-tracks').append(row);
  }

  function collectAudioTrackRows() {
    const rows = [];
    for (const row of document.querySelectorAll('#rendition-audio-tracks .audio-track-row')) {
      const name = row.querySelector('.audio-track-name').value.trim();
      if (!name) return { error: 'Every audio track needs a name.' };
      const channels = Number(row.querySelector('.audio-track-channels').value);
      if (!Number.isInteger(channels) || channels < 1 || channels > 16) return { error: 'Audio track channels must be an integer in 1..=16.' };
      rows.push({
        name,
        language: row.querySelector('.audio-track-language').value.trim().toLowerCase(),
        channels,
        description: row.querySelector('.audio-track-description').value.trim(),
      });
    }
    return { tracks: rows };
  }

  async function handleRenditionSubmit(event) {
    event.preventDefault();
    const msg = $('rendition-msg');
    msg.textContent = '';
    const state = app.editingRendition;
    const program = currentProgram();
    if (!state || !program) return;
    const name = $('rendition-name').value.trim();
    if (!name) { msg.textContent = 'Rendition name is required.'; return; }
    const collected = collectAudioTrackRows();
    if (collected.error) { msg.textContent = collected.error; return; }
    const save = $('rendition-save');
    save.disabled = true;
    try {
      if (state.index === null || state.index === undefined) {
        const renditions = structuredRenditions(program);
        renditions.push({ name, audio_tracks: collected.tracks, segments: [] });
        app.depth.rendition = renditions.length - 1;
        app.depth.segment = -1;
        app.depth.material = -1;
        const updated = await saveProgramRenditions(program, renditions, `Rendition ${name} added.`);
        if (!updated) return;
      } else {
        const ri = state.index;
        const reply = await fetchJson(`/api/programs/${program.id}/renditions/${ri}/audio-tracks`, {
          method: 'PUT',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ audio_tracks: collected.tracks }),
        });
        let updated = reply && reply.program ? reply.program : program;
        replaceProgramLocal(updated);
        const renditions = structuredRenditions(updated);
        if (renditions[ri] && renditions[ri].name !== name) {
          renditions[ri].name = name;
          updated = (await saveProgramRenditions(updated, renditions, null)) || updated;
        } else {
          toast(`Rendition ${name} audio tracks saved.`, 'ok');
        }
        renderPrograms(true);
        refreshAll();
      }
      closeDialog('dialog-rendition');
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Rendition save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  function openSegmentDialog(program, ri, si) {
    if (!program) return;
    const renditions = structuredRenditions(program);
    const rendition = renditions[ri];
    if (!rendition) { toast('Add a rendition first.', 'error'); return; }
    const existing = si !== null && rendition.segments[si] ? rendition.segments[si] : null;
    app.editingSegment = { programId: program.id, ri, si };
    $('dialog-segment-title').textContent = existing ? 'Edit Segment' : 'Configure Segment';
    $('segment-name').value = existing ? existing.name : `Segment ${rendition.segments.length + 1}`;
    $('segment-msg').textContent = '';
    $('segment-msg').className = 'form-msg bad';
    openDialog('dialog-segment');
    translateTree($('dialog-segment'));
    $('segment-name').focus();
  }

  async function handleSegmentSubmit(event) {
    event.preventDefault();
    const msg = $('segment-msg');
    const state = app.editingSegment;
    const program = currentProgram();
    if (!state || !program) return;
    const name = $('segment-name').value.trim();
    if (!name) { msg.textContent = 'Segment name is required.'; return; }
    const renditions = structuredRenditions(program);
    const rendition = renditions[state.ri];
    if (!rendition) { msg.textContent = 'Rendition no longer exists.'; return; }
    if (state.si === null || state.si === undefined) {
      rendition.segments.push({ name, start_condition: defaultCondition('manual'), end_condition: defaultCondition('manual'), materials: [] });
      app.depth.rendition = state.ri;
      app.depth.segment = rendition.segments.length - 1;
      app.depth.material = -1;
    } else if (rendition.segments[state.si]) {
      rendition.segments[state.si].name = name;
    } else {
      msg.textContent = 'Segment no longer exists.';
      return;
    }
    const save = $('segment-save');
    save.disabled = true;
    try {
      const updated = await saveProgramRenditions(program, renditions, state.si === null || state.si === undefined ? `Segment ${name} added.` : `Segment ${name} saved.`);
      if (updated) closeDialog('dialog-segment');
    } finally {
      save.disabled = false;
    }
  }

  function openMaterialDialog(program, ri, si, mi, presetKind, presetResource) {
    if (!program) return;
    const renditions = structuredRenditions(program);
    const segment = renditions[ri] && renditions[ri].segments[si];
    if (!segment) { toast('Select a segment first.', 'error'); return; }
    const existing = mi !== null && segment.materials[mi] ? segment.materials[mi] : null;
    const kind = existing ? existing.kind : (['image', 'video', 'audio', 'text', 'color'].includes(presetKind) ? presetKind : 'image');
    const defaults = {
      image: { name: 'Image material', resource: '', label: '', width: 40, height: 30 },
      video: { name: 'Video material', resource: '', label: '', width: 46, height: 34 },
      audio: { name: 'Audio material', resource: '', label: '', width: 24, height: 14 },
      text: { name: 'Text material', resource: '', label: 'Caption text', width: 40, height: 12 },
      color: { name: 'Color material', resource: '#243349', label: '', width: 100, height: 100 },
    }[kind];
    app.editingMaterial = { programId: program.id, ri, si, mi, segmentCount: segment.materials.length };
    $('dialog-material-title').textContent = existing ? 'Edit Material' : 'Configure Material';
    $('material-name').value = existing ? existing.name : defaults.name;
    $('material-kind').value = kind;
    $('material-resource').value = existing ? existing.resource : (presetResource || defaults.resource);
    $('material-label').value = existing ? existing.label : defaults.label;
    $('material-x').value = existing ? String(existing.x) : '10';
    $('material-y').value = existing ? String(existing.y) : '10';
    $('material-width').value = existing ? String(existing.width) : String(defaults.width);
    $('material-height').value = existing ? String(existing.height) : String(defaults.height);
    $('material-opacity').value = existing ? String(existing.opacity) : '1';
    $('material-z').value = existing ? String(existing.z) : String(segment.materials.length);
    $('material-msg').textContent = '';
    $('material-msg').className = 'form-msg bad';
    openDialog('dialog-material');
    translateTree($('dialog-material'));
    $('material-name').focus();
  }

  async function handleMaterialSubmit(event) {
    event.preventDefault();
    const msg = $('material-msg');
    msg.textContent = '';
    const state = app.editingMaterial;
    const program = currentProgram();
    if (!state || !program) return;
    const name = $('material-name').value.trim();
    if (!name) { msg.textContent = 'Material name is required.'; return; }
    const num = (id, min, max, label) => {
      const value = Number($(id).value);
      if (!Number.isFinite(value) || value < min || value > max) {
        msg.textContent = `${label} must be a number in ${min}..${max}.`;
        $(id).focus();
        return null;
      }
      return value;
    };
    const x = num('material-x', 0, 100, 'X');
    if (x === null) return;
    const y = num('material-y', 0, 100, 'Y');
    if (y === null) return;
    const width = num('material-width', 1, 100, 'Width');
    if (width === null) return;
    const height = num('material-height', 1, 100, 'Height');
    if (height === null) return;
    const opacity = num('material-opacity', 0, 1, 'Opacity');
    if (opacity === null) return;
    const z = num('material-z', 0, 999, 'Z-order');
    if (z === null) return;
    if (x + width > 100.01 || y + height > 100.01) {
      msg.textContent = 'Layer must fit inside the 16:9 stage (X + Width ≤ 100 and Y + Height ≤ 100).';
      return;
    }
    const material = {
      ...(state.mi !== null && structuredRenditions(program)[state.ri].segments[state.si].materials[state.mi]
        ? structuredRenditions(program)[state.ri].segments[state.si].materials[state.mi]
        : {}),
      name,
      kind: $('material-kind').value,
      resource: $('material-resource').value.trim(),
      label: $('material-label').value.trim(),
      x: Math.round(x * 10) / 10,
      y: Math.round(y * 10) / 10,
      width: Math.round(width * 10) / 10,
      height: Math.round(height * 10) / 10,
      opacity: Math.round(opacity * 100) / 100,
      z: Math.round(z),
    };
    const renditions = structuredRenditions(program);
    const segment = renditions[state.ri] && renditions[state.ri].segments[state.si];
    if (!segment) { msg.textContent = 'Segment no longer exists.'; return; }
    if (state.mi === null || state.mi === undefined) {
      segment.materials.push(material);
      app.depth.material = segment.materials.length - 1;
    } else if (segment.materials[state.mi]) {
      segment.materials[state.mi] = material;
    } else {
      msg.textContent = 'Material no longer exists.';
      return;
    }
    const save = $('material-save');
    save.disabled = true;
    try {
      const updated = await saveProgramRenditions(program, renditions, `Material ${name} saved.`);
      if (updated) closeDialog('dialog-material');
    } finally {
      save.disabled = false;
    }
  }

  function openTriggerDialog() {
    const program = currentProgram();
    if (!program) return;
    const renditions = structuredRenditions(program);
    const depth = depthSelection(program, renditions);
    const segment = depth.rendition >= 0 && depth.segment >= 0 ? renditions[depth.rendition].segments[depth.segment] : null;
    if (!segment) { toast('Select a segment first.', 'error'); return; }
    app.editingConditions = { programId: program.id, ri: depth.rendition, si: depth.segment };
    const fill = (prefix, condition) => {
      const c = normalizeConditionValue(condition);
      const select = $(`trigger-${prefix}-type`);
      const known = ['manual', 'time', 'gpio', 'audio_level', 'playlist_end', 'webhook', 'custom'];
      if (!known.includes(c.type) && !select.querySelector(`option[value="${c.type.replace(/"/g, '')}"]`)) {
        select.append(el('option', { value: c.type }, c.type));
      }
      select.value = c.type;
      $(`trigger-${prefix}-value`).value = c.value;
      $(`trigger-${prefix}-offset`).value = String(c.offset_ms);
    };
    fill('start', segment.start_condition);
    fill('end', segment.end_condition);
    $('trigger-msg').textContent = '';
    $('trigger-msg').className = 'form-msg bad';
    $('dialog-trigger-title').textContent = 'Trigger Conditions';
    openDialog('dialog-trigger-conditions');
    translateTree($('dialog-trigger-conditions'));
  }

  async function saveTriggerConditions() {
    const msg = $('trigger-msg');
    msg.textContent = '';
    const state = app.editingConditions;
    const program = currentProgram();
    if (!state || !program) return;
    const read = (prefix) => {
      const offset = Number($(`trigger-${prefix}-offset`).value);
      return { type: $(`trigger-${prefix}-type`).value, value: $(`trigger-${prefix}-value`).value.trim(), offset_ms: Number.isFinite(offset) ? Math.round(offset) : 0 };
    };
    const start = read('start');
    const end = read('end');
    if ((start.type === 'time' || start.type === 'audio_level' || start.type === 'gpio') && !start.value && start.type !== 'time' && start.type !== 'audio_level') {
      msg.textContent = 'Start value is required for this condition type.';
      return;
    }
    const button = $('trigger-save');
    button.disabled = true;
    try {
      const reply = await fetchJson(`/api/programs/${program.id}/renditions/${state.ri}/segments/${state.si}/conditions`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ start, end }),
      });
      if (reply && reply.program) replaceProgramLocal(reply.program);
      closeDialog('dialog-trigger-conditions');
      toast('Trigger conditions saved.', 'ok');
      renderPrograms(true);
      refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Trigger conditions failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
    }
  }

  async function moveRendition(program, ri, delta) {
    const target = ri + delta;
    const renditions = structuredRenditions(program);
    if (target < 0 || target >= renditions.length) return;
    [renditions[ri], renditions[target]] = [renditions[target], renditions[ri]];
    if (app.depth.rendition === ri) app.depth.rendition = target;
    else if (app.depth.rendition === target) app.depth.rendition = ri;
    await saveProgramRenditions(program, renditions, 'Rendition order saved.');
  }

  async function copyRendition(program, ri) {
    const renditions = structuredRenditions(program);
    if (!renditions[ri]) return;
    const clone = JSON.parse(JSON.stringify(renditions[ri]));
    clone.name = `${clone.name} copy`.slice(0, 120);
    renditions.splice(ri + 1, 0, clone);
    app.depth.rendition = ri + 1;
    app.depth.segment = 0;
    app.depth.material = 0;
    await saveProgramRenditions(program, renditions, `Rendition ${clone.name} copied.`);
  }

  async function removeRendition(program, ri) {
    const renditions = structuredRenditions(program);
    if (!renditions[ri]) return;
    const removed = renditions.splice(ri, 1)[0];
    clampDepth(renditions);
    await saveProgramRenditions(program, renditions, `Rendition ${removed.name} removed.`);
  }

  async function moveSegment(program, ri, si, delta) {
    const renditions = structuredRenditions(program);
    const segments = renditions[ri] && renditions[ri].segments;
    if (!segments) return;
    const target = si + delta;
    if (target < 0 || target >= segments.length) return;
    [segments[si], segments[target]] = [segments[target], segments[si]];
    if (app.depth.rendition === ri) {
      if (app.depth.segment === si) app.depth.segment = target;
      else if (app.depth.segment === target) app.depth.segment = si;
    }
    await saveProgramRenditions(program, renditions, 'Segment order saved.');
  }

  async function removeSegment(program, ri, si) {
    const renditions = structuredRenditions(program);
    const segments = renditions[ri] && renditions[ri].segments;
    if (!segments || !segments[si]) return;
    const removed = segments.splice(si, 1)[0];
    clampDepth(renditions);
    await saveProgramRenditions(program, renditions, `Segment ${removed.name} removed.`);
  }

  async function makeSegmentActive(program, ri, si) {
    const renditions = structuredRenditions(program);
    let found = false;
    for (const rendition of renditions) {
      for (const segment of rendition.segments) {
        const active = rendition === renditions[ri] && segment === renditions[ri].segments[si];
        segment.active = active;
        if (active) found = true;
      }
    }
    if (!found) return;
    app.depth.rendition = ri;
    app.depth.segment = si;
    await saveProgramRenditions(program, renditions, 'Active segment updated.');
  }

  async function moveMaterial(program, ri, si, mi, delta) {
    const renditions = structuredRenditions(program);
    const materials = renditions[ri] && renditions[ri].segments[si] && renditions[ri].segments[si].materials;
    if (!materials) return;
    const target = mi + delta;
    if (target < 0 || target >= materials.length) return;
    [materials[mi], materials[target]] = [materials[target], materials[mi]];
    if (app.depth.rendition === ri && app.depth.segment === si) {
      if (app.depth.material === mi) app.depth.material = target;
      else if (app.depth.material === target) app.depth.material = mi;
    }
    await saveProgramRenditions(program, renditions, 'Material order saved.');
  }

  async function duplicateMaterial(program, ri, si, mi) {
    const renditions = structuredRenditions(program);
    const segment = renditions[ri] && renditions[ri].segments[si];
    if (!segment || !segment.materials[mi]) return;
    const clone = JSON.parse(JSON.stringify(segment.materials[mi]));
    clone.name = `${clone.name} copy`.slice(0, 120);
    clone.x = Math.min(100 - clone.width, clone.x + 3);
    clone.y = Math.min(100 - clone.height, clone.y + 3);
    clone.z = segment.materials.length;
    segment.materials.splice(mi + 1, 0, clone);
    app.depth.rendition = ri;
    app.depth.segment = si;
    app.depth.material = mi + 1;
    await saveProgramRenditions(program, renditions, `Material ${clone.name} duplicated.`);
  }

  async function removeMaterial(program, ri, si, mi) {
    const renditions = structuredRenditions(program);
    const segment = renditions[ri] && renditions[ri].segments[si];
    if (!segment || !segment.materials[mi]) return;
    const removed = segment.materials.splice(mi, 1)[0];
    clampDepth(renditions);
    await saveProgramRenditions(program, renditions, `Material ${removed.name} removed.`);
  }

  /* ---------- Resource Browser (backed by GET /api/assets) ---------- */

  function resourceKindOf(name) {
    const lower = String(name || '').toLowerCase();
    if (/\.(png|jpe?g|gif|webp|bmp|svg|ico|tiff?)$/.test(lower)) return 'image';
    if (/\.(mp4|mov|mkv|webm|avi|m4v|ts|m2ts|mxf)$/.test(lower)) return 'video';
    if (/\.(mp3|wav|aac|flac|ogg|m4a|ac3|opus)$/.test(lower)) return 'audio';
    return 'text';
  }

  function resourceMatches(resource, kind, query) {
    if (kind !== 'all' && kind !== 'text' && resourceKindOf(resource.name) !== kind) return false;
    if (kind === 'text' && resourceKindOf(resource.name) !== 'text') return false;
    if (query && !String(resource.name || '').toLowerCase().includes(query.toLowerCase())) return false;
    return true;
  }

  function openResourceBrowser(onSelect, current) {
    app.resourceTarget = typeof onSelect === 'function' ? onSelect : null;
    app.resourceSelection = current || '';
    const input = document.querySelector('#dialog-resource-browser #resource-browser-filter');
    if (input) input.value = app.resourceQuery || '';
    const kind = document.querySelector('#dialog-resource-browser #resource-browser-kind');
    if (kind) kind.value = app.resourceKindFilter || 'all';
    $('resource-browser-msg').textContent = '';
    $('resource-browser-msg').className = 'form-msg';
    renderResourceBrowser();
    openDialog('dialog-resource-browser');
    translateTree($('dialog-resource-browser'));
  }

  function renderResourceBrowser() {
    const kind = app.resourceKindFilter || 'all';
    $('resource-browser-path').textContent = `/assets/${kind}`;
    const list = $('resource-browser-list');
    const preview = $('resource-browser-preview');
    const resources = Array.isArray(app.assets) ? app.assets : [];
    const filtered = resources.filter((resource) => resource && resourceMatches(resource, kind, app.resourceQuery || ''));
    if (!app.assetsLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, app.assetsError || 'Resource library unavailable.'));
    } else if (!filtered.length) {
      list.replaceChildren(el('li', { class: 'entity-note' }, resources.length ? 'No resources match this filter.' : 'No resources yet. Use Upload Asset to add files to /api/assets.'));
    } else {
      list.replaceChildren(...filtered.map((resource) => {
        const name = String(resource.name ?? '');
        const rkind = resourceKindOf(name);
        const selected = app.resourceSelection === name;
        return el('li', {},
          el('button', {
            type: 'button',
            class: `resource-item${selected ? ' is-selected' : ''}`,
            'data-resource-name': name,
            'aria-pressed': selected ? 'true' : 'false',
            title: `Preview resource ${name}`,
            onclick: () => {
              app.resourceSelection = name;
              renderResourceBrowser();
            },
          },
            el('span', { class: 'resource-icon', 'aria-hidden': 'true', text: rkind === 'image' ? '▣' : (rkind === 'video' ? '▶' : (rkind === 'audio' ? '♪' : '≡')) }),
            el('span', { class: 'entity-name', text: name }),
            el('span', { class: 'resource-meta', text: `${rkind} · ${Number(resource.size) || 0} bytes` })));
      }));
    }
    const selectedResource = resources.find((resource) => resource && resource.name === app.resourceSelection);
    if (!selectedResource) {
      preview.replaceChildren(
        el('strong', { text: 'No resource selected' }),
        el('p', { class: 'note', text: 'Select a file to preview its metadata. Selecting a resource fills the material Resource field.' }));
      return;
    }
    const name = String(selectedResource.name ?? '');
    const rkind = resourceKindOf(name);
    const nodes = [
      el('strong', { text: name }),
      el('dl', { class: 'kv compact' },
        el('dt', { text: 'Kind' }), el('dd', { text: rkind }),
        el('dt', { text: 'Size' }), el('dd', { text: `${Number(selectedResource.size) || 0} bytes` }),
        el('dt', { text: 'Origin' }), el('dd', {}, el('code', { text: 'GET /api/assets' }))),
      el('p', { class: 'note', text: 'Asset metadata is listed from the asset store; bytes are not streamed by this preview.' }),
    ];
    preview.replaceChildren(...nodes);
  }

  function handleResourceSelect() {
    const name = app.resourceSelection;
    if (!name) {
      $('resource-browser-msg').textContent = 'Select a resource first.';
      $('resource-browser-msg').className = 'form-msg bad';
      return;
    }
    const callback = app.resourceTarget;
    closeDialog('dialog-resource-browser');
    if (callback) callback(name);
    toast(`Resource ${name} selected.`, 'ok');
  }

  /* ---------- Assets ---------- */

  function renderAssets(force = false) {
    const sig = JSON.stringify({ loaded: app.assetsLoaded, error: app.assetsError, assets: app.assets });
    if (!force && sig === app.sig.assets) return;
    app.sig.assets = sig;
    const list = $('asset-list');
    const empty = $('asset-empty');
    if (!list) return;
    if (!app.assetsLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, app.assetsError || 'Asset library unavailable.'));
      empty.hidden = true;
      return;
    }
    if (app.assets.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
      return;
    }
    empty.hidden = true;
    list.replaceChildren(...app.assets.map((asset) => el('li', { class: 'entity-item asset-row' },
      el('span', { class: 'entity-row' },
        el('span', { class: 'entity-name', text: String(asset.name ?? '') }),
        el('span', { class: 'entity-meta', text: `${Number(asset.size) || 0} bytes` })),
      el('div', { class: 'toolbar-actions' },
        el('button', {
          class: 'btn btn-sm btn-danger',
          type: 'button',
          title: `Remove ${String(asset.name ?? '')}`,
          onclick: () => deleteAsset(String(asset.name ?? '')),
        }, 'Remove')))));
  }

  function openAssetsDialog() {
    closeMenus();
    $('asset-msg').textContent = '';
    $('asset-msg').className = 'form-msg';
    renderAssets(true);
    openDialog('dialog-assets');
    const input = $('asset-file');
    if (input) input.focus();
  }

  function fileToBase64(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        const result = typeof reader.result === 'string' ? reader.result : '';
        const comma = result.indexOf(',');
        resolve(comma >= 0 ? result.slice(comma + 1) : result);
      };
      reader.onerror = () => reject(new Error('could not read the selected file'));
      reader.readAsDataURL(file);
    });
  }

  async function handleAssetUpload(event) {
    event.preventDefault();
    const msg = $('asset-msg');
    const input = $('asset-file');
    const button = $('asset-upload');
    msg.textContent = '';
    msg.className = 'form-msg';
    const file = input.files && input.files[0];
    if (!file) {
      msg.textContent = 'Choose a file to upload.';
      msg.className = 'form-msg bad';
      return;
    }
    if (file.size > 5 * 1024 * 1024) {
      msg.textContent = 'File exceeds the 5 MB asset limit.';
      msg.className = 'form-msg bad';
      return;
    }
    button.disabled = true;
    const label = button.textContent;
    button.textContent = 'Uploading…';
    try {
      const content_base64 = await fileToBase64(file);
      const reply = await fetchJson('/api/assets', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: file.name, content_base64 }),
      });
      const name = reply && reply.asset ? reply.asset.name : file.name;
      msg.textContent = `Uploaded ${name}.`;
      msg.className = 'form-msg ok';
      input.value = '';
      toast(`Asset ${name} uploaded.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Upload failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Asset upload failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  async function deleteAsset(name) {
    try {
      await fetchJson(`/api/assets/${encodeURIComponent(name)}`, { method: 'DELETE' });
      toast(`Asset ${name} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove asset failed — ${err.message}`, 'error');
    }
  }

  /* ---------- Encoders (encoders, validated streams, live workers) ---------- */

  const VIDEO_PROFILES = {
    h264: ['baseline', 'main', 'high'],
    hevc: ['main', 'main10'],
    av1: ['main', 'main10'],
    none: [],
  };

  function codecLabel(codec) {
    return { h264: 'H.264', hevc: 'HEVC', av1: 'AV1', none: 'None' }[codec] || String(codec || '—');
  }

  function audioCodecLabel(codec) {
    return { aac: 'AAC', opus: 'Opus', mp3: 'MP3', ac3: 'AC-3', none: 'None' }[codec] || String(codec || '—');
  }

  function currentEncoder() {
    return app.encoders.find((encoder) => encoder && encoder.id === app.selectedEncoder) || null;
  }

  function replaceEncoderLocal(encoder) {
    if (!encoder || !Number.isInteger(encoder.id)) return;
    const index = app.encoders.findIndex((item) => item && item.id === encoder.id);
    if (index >= 0) app.encoders[index] = encoder;
    else app.encoders.push(encoder);
    app.sig.encoders = '';
  }

  function streamVideoText(stream) {
    if (stream.video_codec === 'none') return 'Audio only';
    return `${codecLabel(stream.video_codec)} ${stream.video_profile || ''} · ${stream.width}×${stream.height} @ ${stream.framerate} fps`;
  }

  function streamVideoDetail(stream) {
    if (stream.video_codec === 'none') return '—';
    return `${Number(stream.video_bitrate_kbps) || 0} kbps ${String(stream.rate_control || '').toUpperCase()} · GOP ${stream.keyframe_interval}`;
  }

  function streamAudioText(stream) {
    if (stream.audio_codec === 'none') return 'No audio';
    return `${audioCodecLabel(stream.audio_codec)} · ${Number(stream.audio_bitrate_kbps) || 0} kbps · ${Number(stream.audio_sample_rate) || 0} Hz · ${stream.audio_channels} ch`;
  }

  function selectEncoder(id) {
    if (!Number.isInteger(id) || app.selectedEncoder === id) return;
    app.selectedEncoder = id;
    hideStreamMenu();
    renderEncoders(true);
  }

  function hideStreamMenu() {
    const menu = $('encoder-stream-menu');
    if (menu) menu.hidden = true;
    const button = $('encoder-add-stream');
    if (button) button.setAttribute('aria-expanded', 'false');
  }

  function renderStreamPresetMenu() {
    const menu = $('encoder-stream-menu');
    if (!menu) return;
    const items = [];
    items.push(el('div', { class: 'menu-group', text: 'Add from preset' }));
    for (const preset of app.presets) {
      items.push(el('button', {
        class: 'menu-item',
        type: 'button',
        role: 'menuitem',
        'data-add-preset': String(preset.name || ''),
        title: `Add preset ${preset.name}`,
      },
        el('strong', { text: String(preset.name || 'Preset') }),
        el('small', { text: `${streamVideoText(preset)} · ${streamAudioText(preset)}` })));
    }
    items.push(el('div', { class: 'menu-sep', role: 'separator' }));
    items.push(el('button', {
      class: 'menu-item',
      type: 'button',
      role: 'menuitem',
      'data-stream-action': 'custom',
      title: 'Create a custom stream.',
    }, 'Custom Stream', el('small', { text: 'Pick codecs, resolution, bitrate and audio by hand.' })));
    items.push(el('button', {
      class: 'menu-item',
      type: 'button',
      role: 'menuitem',
      'data-stream-action': 'all',
      title: 'Add all presets.',
    }, 'All Presets', el('small', { text: 'Add every built-in preset as a stream on this encoder.' })));
    menu.replaceChildren(...items);
  }

  function renderEncoders(force = false) {
    if (app.encodersLoaded) {
      if (app.encoders.length === 0) app.selectedEncoder = null;
      else if (app.selectedEncoder === null || !app.encoders.some((encoder) => encoder && encoder.id === app.selectedEncoder)) {
        app.selectedEncoder = app.encoders[0].id;
      }
    }
    const sig = JSON.stringify({
      loaded: app.encodersLoaded,
      error: app.encodersError,
      encoders: app.encoders,
      presets: app.presets,
      selected: app.selectedEncoder,
    });
    if (!force && sig === app.sig.encoders) return;
    app.sig.encoders = sig;

    const pill = $('encoders-pill');
    if (pill) pill.textContent = app.encodersLoaded ? `Live · ${app.encoders.length} encoder${app.encoders.length === 1 ? '' : 's'}` : 'unavailable';

    const list = $('encoder-list');
    const empty = $('encoder-list-empty');
    if (!app.encodersLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Encoders unavailable — ${app.encodersError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.encoders.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.encoders.map((encoder) => {
        const selected = encoder.id === app.selectedEncoder;
        const streams = Array.isArray(encoder.streams) ? encoder.streams : [];
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${selected ? ' is-selected' : ''}`,
            'data-encoder-id': String(encoder.id),
            'aria-pressed': selected ? 'true' : 'false',
            title: `View encoder #${encoder.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${encoder.id}` }),
              el('span', { class: 'entity-name', text: String(encoder.name ?? '') }),
              el('span', { class: 'entity-meta', text: `${streams.length} stream${streams.length === 1 ? '' : 's'}` })),
            el('span', { class: 'entity-sub', text: `type: ${String(encoder.encoder_type || 'software')}` })));
      }));
    }

    const encoder = currentEncoder();
    const detail = $('encoder-detail-kv');
    for (const id of ['encoder-edit-button', 'encoder-copy-button', 'encoder-remove-button']) $(id).disabled = !encoder;
    if (!encoder) {
      detail.replaceChildren(el('dd', { class: 'kv-empty' }, app.encodersLoaded ? 'No encoder selected. Use + to add one.' : 'Encoders unavailable.'));
    } else {
      const streams = Array.isArray(encoder.streams) ? encoder.streams : [];
      const videoStreams = streams.filter((stream) => stream.video_codec !== 'none').length;
      const audioOnly = streams.filter((stream) => stream.video_codec === 'none').length;
      const rows = [
        ['Encoder', `#${encoder.id} · ${String(encoder.name ?? '')}`],
        ['Type', String(encoder.encoder_type || 'software')],
        ['Streams', String(streams.length)],
        ['Video streams', String(videoStreams)],
        ['Audio-only streams', String(audioOnly)],
        ['Built-in presets', String(app.presets.length)],
      ];
      const frag = [];
      for (const [term, value] of rows) frag.push(el('dt', { text: term }), el('dd', {}, el('code', { text: value })));
      detail.replaceChildren(...frag);
    }

    const streamPill = $('encoders-streams-pill');
    const tableBody = $('encoder-streams-body');
    if (!encoder) {
      streamPill.textContent = app.encodersLoaded ? 'no encoder' : 'unavailable';
      streamPill.className = 'pill pill-quiet';
      tableBody.replaceChildren(el('tr', { class: 'empty-row' },
        el('td', { colspan: '5' },
          el('strong', { text: app.encodersLoaded ? 'No encoder selected' : 'Encoders unavailable' }),
          app.encodersLoaded ? ' Add an encoder with +, then add streams from a preset, as a custom stream or all presets.' : ` ${app.encodersError || ''}`)));
    } else {
      const streams = Array.isArray(encoder.streams) ? encoder.streams : [];
      streamPill.textContent = `${streams.length} stream${streams.length === 1 ? '' : 's'}`;
      streamPill.className = 'pill pill-ok';
      if (!streams.length) {
        tableBody.replaceChildren(el('tr', { class: 'empty-row' },
          el('td', { colspan: '5' },
            el('strong', { text: 'No streams yet' }),
            ' Use Add a new stream. to add a preset, a custom stream or all presets.')));
      } else {
        tableBody.replaceChildren(...streams.map((stream) => el('tr', {},
          el('td', {},
            el('strong', { text: String(stream.name ?? '') }),
            stream.preset ? el('span', { class: 'pill pill-quiet', text: String(stream.preset), title: 'Added from preset' }) : null),
          el('td', {},
            el('span', { text: streamVideoText(stream) }),
            el('span', { class: 'entity-sub', text: streamVideoDetail(stream) })),
          el('td', { text: streamAudioText(stream) }),
          el('td', {},
            el('span', { class: 'pill pill-quiet', text: stream.preset ? 'preset' : 'custom' }),
            el('span', { class: 'entity-sub', text: `keyframe ${stream.keyframe_interval || 0}` })),
          el('td', { class: 'col-actions' },
            el('button', {
              class: 'btn btn-sm', type: 'button', title: 'Edit Stream',
              onclick: () => openStreamDialog(encoder, stream),
            }, 'Edit'),
            ' ',
            el('button', {
              class: 'btn btn-sm', type: 'button', title: 'Duplicate this stream.',
              onclick: () => duplicateStream(encoder, stream),
            }, 'Duplicate'),
            ' ',
            el('button', {
              class: 'btn btn-sm btn-danger', type: 'button', title: 'Remove this stream.',
              onclick: () => removeStream(encoder, stream),
            }, 'Remove')))));
      }
    }
    const addButton = $('encoder-add-stream');
    if (addButton) addButton.disabled = !encoder;
    const customButton = $('encoder-custom-stream');
    if (customButton) customButton.disabled = !encoder;
    renderStreamPresetMenu();
    translateScreen('encoders');
  }

  function openEncoderDialog(encoder) {
    const editing = Boolean(encoder);
    app.editingEncoder = editing ? encoder.id : null;
    $('dialog-encoder-title').textContent = editing ? 'Edit Encoder' : 'Configure Encoder';
    $('encoder-dialog-name').value = editing ? String(encoder.name ?? '') : '';
    $('encoder-dialog-type').value = editing && ['software', 'hardware', 'custom'].includes(encoder.encoder_type) ? encoder.encoder_type : 'software';
    $('encoder-dialog-msg').textContent = '';
    $('encoder-dialog-msg').className = 'form-msg bad';
    openDialog('dialog-encoder');
    translateTree($('dialog-encoder'));
    $('encoder-dialog-name').focus();
  }

  async function handleEncoderSubmit(event) {
    event.preventDefault();
    const msg = $('encoder-dialog-msg');
    msg.textContent = '';
    const name = $('encoder-dialog-name').value.trim();
    const encoderType = $('encoder-dialog-type').value;
    if (!name) { msg.textContent = 'Encoder name is required.'; $('encoder-dialog-name').focus(); return; }
    if (!['software', 'hardware', 'custom'].includes(encoderType)) { msg.textContent = 'Choose a valid encoder type.'; return; }
    const editing = Number.isInteger(app.editingEncoder);
    const save = $('encoder-dialog-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/encoders/${app.editingEncoder}`, {
            method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name, encoder_type: encoderType }),
          })
        : await fetchJson('/api/encoders', {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name, encoder_type: encoderType }),
          });
      const encoder = reply && reply.encoder ? reply.encoder : null;
      const id = editing ? app.editingEncoder : (reply && reply.id);
      if (encoder) replaceEncoderLocal(encoder);
      if (Number.isInteger(id)) app.selectedEncoder = id;
      closeDialog('dialog-encoder');
      toast(editing ? `Encoder #${id} updated.` : `Encoder #${id} added.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Encoder save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function copySelectedEncoder() {
    const encoder = currentEncoder();
    if (!encoder) return;
    try {
      const reply = await fetchJson(`/api/encoders/${encoder.id}/copy`, { method: 'POST' });
      if (reply && reply.encoder) replaceEncoderLocal(reply.encoder);
      if (reply && Number.isInteger(reply.id)) app.selectedEncoder = reply.id;
      toast(`Encoder #${encoder.id} copied to #${reply && reply.id}.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      toast(`Copy encoder failed — ${err.message}`, 'error');
    }
  }

  async function removeSelectedEncoder() {
    const encoder = currentEncoder();
    if (!encoder) return;
    try {
      await fetchJson(`/api/encoders/${encoder.id}`, { method: 'DELETE' });
      app.encoders = app.encoders.filter((item) => item && item.id !== encoder.id);
      app.selectedEncoder = null;
      app.sig.encoders = '';
      toast(`Encoder #${encoder.id} removed.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      toast(`Remove encoder failed — ${err.message}`, 'error');
    }
  }

  function populateStreamProfiles(codec, selected) {
    const select = $('stream-video-profile');
    const profiles = VIDEO_PROFILES[codec] || [];
    select.replaceChildren(...profiles.map((profile) => el('option', { value: profile }, profile)));
    if (selected && profiles.includes(selected)) select.value = selected;
    else if (profiles.length) select.value = profiles[profiles.length - 1];
  }

  function syncStreamCodecFields(keepProfile) {
    const videoCodec = $('stream-video-codec').value;
    populateStreamProfiles(videoCodec, keepProfile);
    for (const field of document.querySelectorAll('#stream-video-fields .field')) {
      const label = field.querySelector('label');
      if (label && label.textContent.trim().startsWith('Video codec')) continue;
      field.hidden = videoCodec === 'none';
    }
    const audioCodec = $('stream-audio-codec').value;
    for (const field of document.querySelectorAll('#stream-audio-fields .field')) {
      const label = field.querySelector('label');
      if (label && label.textContent.trim().startsWith('Audio codec')) continue;
      field.hidden = audioCodec === 'none';
    }
  }

  function openStreamDialog(encoder, stream) {
    if (!encoder) { toast('Select an encoder first.', 'error'); return; }
    const editing = Boolean(stream);
    app.editingStream = { encoderId: encoder.id, streamId: editing ? stream.id : null, preset: editing && stream.preset ? stream.preset : null };
    const s = stream || {
      name: '', video_codec: 'h264', video_profile: 'high', width: 1920, height: 1080, framerate: 30,
      video_bitrate_kbps: 6000, rate_control: 'cbr', keyframe_interval: 60,
      audio_codec: 'aac', audio_bitrate_kbps: 128, audio_sample_rate: 48000, audio_channels: 2,
    };
    $('dialog-stream-title').textContent = editing ? 'Edit Stream' : 'Configure Stream';
    $('stream-preset-note').textContent = app.editingStream.preset
      ? `Based on preset ${app.editingStream.preset}. Saving keeps this stream on encoder #${encoder.id}; validation runs on the server before anything is stored.`
      : `Custom stream on encoder #${encoder.id}. H.264, HEVC or AV1 video with AAC, Opus, MP3 or AC-3 audio; every value is validated on the server.`;
    $('stream-name').value = String(s.name ?? '');
    $('stream-video-codec').value = VIDEO_PROFILES[s.video_codec] ? s.video_codec : (s.video_codec === 'none' ? 'none' : 'h264');
    $('stream-width').value = String(Number.isFinite(Number(s.width)) && Number(s.width) > 0 ? s.width : 1920);
    $('stream-height').value = String(Number.isFinite(Number(s.height)) && Number(s.height) > 0 ? s.height : 1080);
    $('stream-framerate').value = String(Number.isFinite(Number(s.framerate)) && Number(s.framerate) > 0 ? s.framerate : 30);
    $('stream-video-bitrate').value = String(Number.isFinite(Number(s.video_bitrate_kbps)) && Number(s.video_bitrate_kbps) > 0 ? s.video_bitrate_kbps : 4000);
    $('stream-rate-control').value = ['cbr', 'vbr', 'crf'].includes(s.rate_control) ? s.rate_control : 'cbr';
    $('stream-keyframe').value = String(Number.isFinite(Number(s.keyframe_interval)) && Number(s.keyframe_interval) > 0 ? s.keyframe_interval : 60);
    $('stream-audio-codec').value = ['aac', 'opus', 'mp3', 'ac3', 'none'].includes(s.audio_codec) ? s.audio_codec : 'aac';
    $('stream-audio-bitrate').value = String(Number.isFinite(Number(s.audio_bitrate_kbps)) && Number(s.audio_bitrate_kbps) > 0 ? s.audio_bitrate_kbps : 128);
    const sampleRate = Number(s.audio_sample_rate);
    $('stream-audio-sample-rate').value = [32000, 44100, 48000, 96000].includes(sampleRate) ? String(sampleRate) : '48000';
    const channels = Number(s.audio_channels);
    $('stream-audio-channels').value = [1, 2, 6, 8].includes(channels) ? String(channels) : '2';
    syncStreamCodecFields(s.video_profile);
    $('stream-msg').textContent = '';
    $('stream-msg').className = 'form-msg bad';
    openDialog('dialog-stream');
    translateTree($('dialog-stream'));
    $('stream-name').focus();
  }

  function collectStreamForm() {
    const name = $('stream-name').value.trim();
    if (!name) return { error: 'Stream name is required.' };
    if (name.length > 120) return { error: 'Stream name must be at most 120 characters.' };
    const videoCodec = $('stream-video-codec').value;
    const audioCodec = $('stream-audio-codec').value;
    const profiles = VIDEO_PROFILES[videoCodec] || [];
    const payload = {
      name,
      video_codec: videoCodec,
      video_profile: profiles.includes($('stream-video-profile').value) ? $('stream-video-profile').value : (profiles[profiles.length - 1] || ''),
      width: Number($('stream-width').value),
      height: Number($('stream-height').value),
      framerate: Number($('stream-framerate').value),
      video_bitrate_kbps: Number($('stream-video-bitrate').value),
      rate_control: $('stream-rate-control').value,
      keyframe_interval: Number($('stream-keyframe').value),
      audio_codec: audioCodec,
      audio_bitrate_kbps: Number($('stream-audio-bitrate').value),
      audio_sample_rate: Number($('stream-audio-sample-rate').value),
      audio_channels: Number($('stream-audio-channels').value),
      preset: app.editingStream && app.editingStream.preset ? app.editingStream.preset : null,
    };
    if (videoCodec === 'none' && audioCodec === 'none') return { error: 'A stream needs a video codec, an audio codec, or both.' };
    if (videoCodec !== 'none') {
      if (!payload.video_profile) return { error: 'Choose a video profile for the selected codec.' };
      if (!Number.isInteger(payload.width) || payload.width < 16 || payload.width > 7680 || payload.width % 2 !== 0) return { error: 'Width must be an even integer in 16..=7680.' };
      if (!Number.isInteger(payload.height) || payload.height < 16 || payload.height > 4320 || payload.height % 2 !== 0) return { error: 'Height must be an even integer in 16..=4320.' };
      if (!Number.isFinite(payload.framerate) || payload.framerate < 1 || payload.framerate > 120) return { error: 'Framerate must be in 1..=120.' };
      if (!Number.isInteger(payload.video_bitrate_kbps) || payload.video_bitrate_kbps < 16 || payload.video_bitrate_kbps > 200000) return { error: 'Video bitrate must be an integer in 16..=200000 kbps.' };
      if (!['cbr', 'vbr', 'crf'].includes(payload.rate_control)) return { error: 'Rate control must be CBR, VBR or CRF.' };
      if (!Number.isInteger(payload.keyframe_interval) || payload.keyframe_interval < 1 || payload.keyframe_interval > 600) return { error: 'Keyframe interval must be an integer in 1..=600.' };
    }
    if (audioCodec !== 'none') {
      if (!['aac', 'opus', 'mp3', 'ac3'].includes(audioCodec)) return { error: 'Choose a valid audio codec.' };
      if (!Number.isInteger(payload.audio_bitrate_kbps) || payload.audio_bitrate_kbps < 32 || payload.audio_bitrate_kbps > 1024) return { error: 'Audio bitrate must be an integer in 32..=1024 kbps.' };
      if (![32000, 44100, 48000, 96000].includes(payload.audio_sample_rate)) return { error: 'Audio sample rate must be 32000, 44100, 48000 or 96000 Hz.' };
      if (![1, 2, 6, 8].includes(payload.audio_channels)) return { error: 'Audio channels must be 1, 2, 6 or 8.' };
    }
    return { payload };
  }

  async function handleStreamSubmit(event) {
    event.preventDefault();
    const msg = $('stream-msg');
    msg.textContent = '';
    const state = app.editingStream;
    if (!state) return;
    const collected = collectStreamForm();
    if (collected.error) { msg.textContent = collected.error; return; }
    const editing = Number.isInteger(state.streamId);
    const save = $('stream-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/encoders/${state.encoderId}/streams/${state.streamId}`, {
            method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(collected.payload),
          })
        : await fetchJson(`/api/encoders/${state.encoderId}/streams`, {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(collected.payload),
          });
      if (reply && reply.encoder) replaceEncoderLocal(reply.encoder);
      closeDialog('dialog-stream');
      toast(editing ? `Stream ${collected.payload.name} updated.` : `Stream ${collected.payload.name} added.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Stream save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function addStreamFromPreset(preset) {
    const encoder = currentEncoder();
    if (!encoder) { toast('Add an encoder first.', 'error'); return; }
    try {
      const reply = await fetchJson(`/api/encoders/${encoder.id}/streams`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ preset }),
      });
      if (reply && reply.encoder) replaceEncoderLocal(reply.encoder);
      hideStreamMenu();
      const label = preset === '*' ? `${reply && Number.isInteger(reply.added) ? reply.added : app.presets.length} presets` : `preset ${preset}`;
      toast(`Added ${label} to ${encoder.name}.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      hideStreamMenu();
      toast(`Add stream failed — ${err.message}`, 'error');
    }
  }

  async function duplicateStream(encoder, stream) {
    try {
      const reply = await fetchJson(`/api/encoders/${encoder.id}/streams/${stream.id}/copy`, { method: 'POST' });
      if (reply && reply.encoder) replaceEncoderLocal(reply.encoder);
      toast(`Stream ${stream.name} duplicated.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      toast(`Duplicate stream failed — ${err.message}`, 'error');
    }
  }

  async function removeStream(encoder, stream) {
    try {
      const reply = await fetchJson(`/api/encoders/${encoder.id}/streams/${stream.id}`, { method: 'DELETE' });
      if (reply && reply.encoder) replaceEncoderLocal(reply.encoder);
      toast(`Stream ${stream.name} removed.`, 'ok');
      renderEncoders(true);
      await refreshAll();
    } catch (err) {
      toast(`Remove stream failed — ${err.message}`, 'error');
    }
  }

  /* ---------- Channels: captioning preview + /live/captions route screen ---------- */

  function captionPreviewUrl(channelId, machine) {
    const origin = location.origin || '';
    return `${origin}/live/captions/${encodeURIComponent(machine || 'local')}/${channelId}`;
  }

  async function requestChannelPreview(channelId) {
    const reply = await fetchJson(`/api/channels/${channelId}/preview`, { method: 'POST' });
    return reply && reply.preview ? reply.preview : null;
  }

  function formatCueTime(ms) {
    const value = Math.max(0, Number(ms) || 0);
    const hours = Math.floor(value / 3600000);
    const minutes = Math.floor((value % 3600000) / 60000);
    const seconds = Math.floor((value % 60000) / 1000);
    const millis = Math.floor(value % 1000);
    const pad = (n, len) => String(n).padStart(len, '0');
    return `${hours ? `${pad(hours, 2)}:` : ''}${pad(minutes, 2)}:${pad(seconds, 2)}.${pad(millis, 3)}`;
  }

  function renderCaptionTimeline(container, cues) {
    if (!container) return;
    container.replaceChildren();
    if (!cues.length) {
      container.append(el('span', { class: 'caption-timeline-empty', text: 'No caption cues' }));
      if (container.firstChild && container.firstChild.firstChild) localizeTextNode(container.firstChild.firstChild);
      return;
    }
    const total = Math.max(Number(cues[cues.length - 1].end_ms) || 1000, 1000);
    cues.forEach((cue, index) => {
      const start = Math.max(0, Number(cue.start_ms) || 0);
      const end = Math.max(start + 1, Number(cue.end_ms) || start + 1000);
      const block = el('span', {
        class: 'caption-timeline-cue',
        'data-cue-index': String(index),
        title: `${formatCueTime(start)} – ${formatCueTime(end)}`,
      });
      block.style.left = `${Math.min(100, (start / total) * 100)}%`;
      block.style.width = `${Math.max(0.5, Math.min(100, ((end - start) / total) * 100))}%`;
      container.append(block);
    });
  }

  /** Client-side allowlist for sanitized cue styles (defense in depth on top of server sanitizing). */
  function cueStyleColor(value) {
    const lower = String(value || '').trim().toLowerCase();
    const named = ['black', 'white', 'red', 'green', 'blue', 'yellow', 'cyan', 'magenta', 'gray', 'grey', 'orange', 'lime', 'aqua', 'navy', 'teal', 'maroon', 'olive', 'purple', 'silver', 'fuchsia', 'transparent'];
    if (named.includes(lower)) return lower;
    if (/^#[0-9a-f]{3,8}$/.test(lower)) return lower;
    if (/^(rgb|rgba|hsl|hsla)\([0-9.,%\s/]+\)$/.test(lower)) return lower;
    return '';
  }

  function applySafeCueStyle(overlay, rawStyle) {
    const styleText = String(rawStyle || '');
    overlay.dataset.cueStyle = styleText;
    for (const part of styleText.split(';')) {
      const idx = part.indexOf(':');
      if (idx <= 0) continue;
      const key = part.slice(0, idx).trim().toLowerCase();
      const value = part.slice(idx + 1).trim();
      if (!value) continue;
      if (key === 'color') {
        const color = cueStyleColor(value);
        if (color) overlay.style.color = color;
      } else if (key === 'background-color') {
        const color = cueStyleColor(value);
        if (color) overlay.style.backgroundColor = color;
      } else if (key === 'text-align') {
        const lower = value.toLowerCase();
        if (lower === 'start') overlay.style.textAlign = 'left';
        else if (lower === 'end') overlay.style.textAlign = 'right';
        else if (['left', 'center', 'right', 'justify'].includes(lower)) overlay.style.textAlign = lower;
      } else if (key === 'position') {
        const match = /^(\d+(?:\.\d+)?)%$/.exec(value);
        if (match) {
          const pct = Math.max(0, Math.min(100, parseFloat(match[1])));
          overlay.style.left = `${Math.min(92, pct)}%`;
          overlay.style.right = 'auto';
          overlay.style.width = overlay.style.width || '80%';
          overlay.style.transform = 'translateX(-50%)';
        }
      }
    }
  }

  /** Apply a caption cue (with optional WebVTT speaker/region/positioning and sanitized STYLE subset) to an overlay element. */
  function applyCueOverlay(overlay, cue) {
    if (!overlay) return;
    overlay.style.textAlign = '';
    overlay.style.left = '';
    overlay.style.right = '';
    overlay.style.width = '';
    overlay.style.maxWidth = '';
    overlay.style.top = '';
    overlay.style.bottom = '';
    overlay.style.transform = '';
    overlay.style.fontSize = '';
    overlay.style.color = '';
    overlay.style.backgroundColor = '';
    overlay.dataset.cueStyle = '';
    if (!cue) {
      overlay.textContent = '';
      return;
    }
    const speaker = cue.speaker ? `${cue.speaker}: ` : '';
    overlay.textContent = `${speaker}${String(cue.text ?? '')}`;
    const settings = String(cue.settings || '');
    const tokens = {};
    for (const token of settings.split(/\s+/)) {
      const idx = token.indexOf(':');
      if (idx > 0) tokens[token.slice(0, idx).toLowerCase()] = token.slice(idx + 1);
    }
    const pct = (value) => (/^\d+(?:\.\d+)?%$/.test(value || '') ? Math.max(0, Math.min(100, parseFloat(value))) : null);
    const align = tokens.align;
    if (align === 'left' || align === 'start') overlay.style.textAlign = 'left';
    else if (align === 'right' || align === 'end') overlay.style.textAlign = 'right';
    else if (align === 'center' || align === 'middle') overlay.style.textAlign = 'center';
    const size = pct(tokens.size);
    const width = pct(tokens.width);
    const position = tokens.position;
    if (position === 'left') {
      overlay.style.left = '6%';
      overlay.style.right = 'auto';
      if (!overlay.style.textAlign) overlay.style.textAlign = 'left';
    } else if (position === 'right') {
      overlay.style.left = 'auto';
      overlay.style.right = '6%';
      if (!overlay.style.textAlign) overlay.style.textAlign = 'right';
    } else if (position === 'center' || position === 'middle') {
      overlay.style.left = '18%';
      overlay.style.right = '18%';
      if (!overlay.style.textAlign) overlay.style.textAlign = 'center';
    } else {
      const posPct = pct(position);
      if (posPct !== null) {
        overlay.style.left = `${Math.min(92, posPct)}%`;
        overlay.style.right = 'auto';
        overlay.style.width = `${Math.min(90, width || size || 80)}%`;
        overlay.style.transform = 'translateX(-50%)';
      }
    }
    if (width !== null) overlay.style.width = `${Math.min(96, Math.max(5, width))}%`;
    if (size !== null) overlay.style.fontSize = `${Math.min(34, Math.max(11, size * 0.42))}px`;
    const linePct = pct(tokens.line);
    if (linePct !== null) {
      overlay.style.top = `${Math.min(92, linePct)}%`;
      overlay.style.bottom = 'auto';
    } else if (line === 'start' || line === 'top') {
      overlay.style.top = '7%';
      overlay.style.bottom = 'auto';
    }
    const viewport = /^(\d+(?:\.\d+)?)%?,(\d+(?:\.\d+)?)%?$/.exec(tokens.viewportanchor || '');
    if (viewport) {
      const vx = Math.min(95, Math.max(0, Number(viewport[1])));
      const vy = Math.min(95, Math.max(0, Number(viewport[2])));
      overlay.style.left = `${vx}%`;
      overlay.style.top = `${vy}%`;
      overlay.style.right = 'auto';
      overlay.style.bottom = 'auto';
      overlay.style.transform = 'none';
    }
    overlay.dataset.cueSettings = settings;
    applySafeCueStyle(overlay, cue.style);
  }

  function destroyCaptionHls(video) {
    if (video && video.__ocHls) {
      try { video.__ocHls.destroy(); } catch (_) { /* ignore */ }
      video.__ocHls = null;
      video.__ocHlsSource = '';
    }
  }

  /** Bind the channel's same-origin live HLS preview playlist to a preview video element. */
  function applyCaptionVideoPreview(videoId, noteId, preview) {
    const video = $(videoId);
    const note = $(noteId);
    const url = preview && preview.preview_url ? String(preview.preview_url) : '';
    const message = preview && preview.preview_message
      ? String(preview.preview_message)
      : 'No live video preview available yet. Start the channel to produce its HLS preview playlist.';
    if (!video) return;
    if (url) {
      const native = typeof video.canPlayType === 'function'
        && (video.canPlayType('application/vnd.apple.mpegurl') !== '' || video.canPlayType('application/x-mpegURL') !== '');
      const HlsCtor = globalThis.Hls;
      const hlsSupported = Boolean(HlsCtor && typeof HlsCtor.isSupported === 'function' && HlsCtor.isSupported());
      if (native) {
        destroyCaptionHls(video);
        if (video.getAttribute('src') !== url) video.src = url;
        video.hidden = false;
        if (note) {
          note.textContent = `${message} Live playlist: ${url}`;
          translateTree(note);
        }
        if (typeof video.play === 'function') {
          const attempt = video.play();
          if (attempt && typeof attempt.catch === 'function') attempt.catch(() => {});
        }
      } else if (hlsSupported) {
        video.removeAttribute('src');
        video.hidden = false;
        if (video.__ocHls && video.__ocHlsSource === url) {
          if (note) {
            note.textContent = `${message} Live playlist: ${url} — playing through locally vendored hls.js.`;
            translateTree(note);
          }
        } else {
          destroyCaptionHls(video);
          try {
            const hls = new HlsCtor({ enableWorker: true });
            video.__ocHls = hls;
            video.__ocHlsSource = url;
            hls.on(HlsCtor.Events.MANIFEST_PARSED, () => {
              if (typeof video.play === 'function') {
                const attempt = video.play();
                if (attempt && typeof attempt.catch === 'function') attempt.catch(() => {});
              }
            });
            hls.on(HlsCtor.Events.ERROR, (_event, data) => {
              if (data && data.fatal && note && video.__ocHlsSource === url) {
                note.textContent = `${message} Playlist: ${url} — hls.js playback error (${data.details || data.type || 'fatal'}); captions still render on the timeline.`;
                translateTree(note);
              }
            });
            hls.loadSource(url);
            hls.attachMedia(video);
            if (note) {
              note.textContent = `${message} Live playlist: ${url} — playing through locally vendored hls.js.`;
              translateTree(note);
            }
          } catch (err) {
            destroyCaptionHls(video);
            if (note) {
              note.textContent = `${message} Playlist: ${url} — hls.js could not start (${err.message || err}); captions still render on the timeline.`;
              translateTree(note);
            }
          }
        }
      } else {
        destroyCaptionHls(video);
        if (typeof video.pause === 'function') video.pause();
        video.removeAttribute('src');
        video.hidden = false;
        if (note) {
          note.textContent = `${message} Playlist: ${url} — native HLS playback and local hls.js are unavailable in this browser; captions still render on the timeline.`;
          translateTree(note);
        }
      }
    } else {
      destroyCaptionHls(video);
      if (typeof video.pause === 'function') video.pause();
      video.removeAttribute('src');
      if (typeof video.load === 'function') video.load();
      if (note) {
        note.textContent = message;
        translateTree(note);
      }
    }
  }

  function downloadTextFile(text, filename, mediaType) {
    const blob = new Blob([String(text ?? '')], { type: mediaType || 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = filename;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  async function exportChannelCaptions(format) {
    const id = app.captionPreviewChannelId;
    const msg = $('caption-preview-msg');
    if (!Number.isInteger(id)) {
      if (msg) { msg.textContent = 'Select a channel first.'; msg.className = 'form-msg bad'; }
      return;
    }
    try {
      const reply = await fetchJson(`/api/channels/${id}/captions/export?format=${encodeURIComponent(format)}`);
      const filename = reply.filename || `channel-${id}.${format === 'cea608' ? 'scc' : format}`;
      downloadTextFile(reply.content, filename, format === 'vtt' ? 'text/vtt;charset=utf-8' : (format === 'srt' ? 'application/x-subrip;charset=utf-8' : 'text/plain;charset=utf-8'));
      if (msg) {
        msg.textContent = `Exported ${reply.count} cue${reply.count === 1 ? '' : 's'} as ${String(reply.format || format).toUpperCase()} (${filename}).`;
        msg.className = 'form-msg ok';
      }
      toast(`Caption export ready: ${filename}.`, 'ok');
    } catch (err) {
      if (msg) {
        msg.textContent = `Export failed — ${err.message || err}`;
        msg.className = 'form-msg bad';
      }
      toast(`Caption export failed — ${err.message || err}`, 'error');
    }
  }

  function renderCaptionCueList(listId, cues, onSelect) {
    const list = $(listId);
    if (!list) return;
    list.replaceChildren(...cues.map((cue, index) => el('li', {
      'data-cue-index': String(index),
      onclick: onSelect ? () => onSelect(index) : null,
    },
      el('time', { text: `${formatCueTime(cue.start_ms)} – ${formatCueTime(cue.end_ms)}` }),
      el('span', { text: String(cue.text ?? '') }))));
  }

  function stopDialogCaptionPreview() {
    if (app.captionDialogTimer) {
      clearTimeout(app.captionDialogTimer);
      clearInterval(app.captionDialogTimer);
      app.captionDialogTimer = null;
    }
  }

  function openCaptionPreviewDialog(channel) {
    if (!channel) { toast('Select a channel first.', 'error'); return; }
    stopDialogCaptionPreview();
    app.captionPreviewChannelId = channel.id;
    app.captionPreviewCues = Array.isArray(channel.caption_cues) ? channel.caption_cues : [];
    const storedCount = app.captionPreviewCues.length;
    $('caption-preview-url').value = captionPreviewUrl(channel.id, 'local');
    $('caption-preview-state').textContent = channel.captioning ? 'captioning enabled' : 'captioning disabled';
    $('caption-preview-state').className = `pill ${channel.captioning ? 'pill-ok' : 'pill-quiet'}`;
    $('caption-preview-caption').textContent = channel.captioning
      ? 'Press StartPreview to request the captioning preview.'
      : 'Captioning is disabled on this channel. Enable it in Configure Channel to see cues.';
    $('caption-preview-cue-list').replaceChildren();
    renderCaptionTimeline($('caption-preview-timeline'), []);
    $('caption-preview-msg').textContent = '';
    $('caption-preview-msg').className = 'form-msg';
    $('caption-file').value = '';
    $('caption-format').value = 'auto';
    $('caption-text').value = storedCount ? JSON.stringify({ cues: app.captionPreviewCues }, null, 2) : '';
    applyCaptionVideoPreview('caption-preview-video', 'caption-preview-video-note', null);
    $('caption-track-pill').textContent = storedCount ? `${storedCount} stored cues` : 'no captions uploaded';
    $('dialog-caption-preview-title').textContent = `Channel Captioning Preview · #${channel.id} ${String(channel.name ?? '')}`;
    openDialog('dialog-caption-preview');
    translateTree($('dialog-caption-preview'));
  }

  async function handleCaptionFileImport() {
    const input = $('caption-file');
    const msg = $('caption-preview-msg');
    const file = input.files && input.files[0];
    if (!file) return;
    try {
      let text = '';
      if (typeof file.text === 'function') {
        text = await file.text();
      } else {
        text = await new Promise((resolve, reject) => {
          const reader = new FileReader();
          reader.onload = () => resolve(String(reader.result || ''));
          reader.onerror = () => reject(new Error('could not read the selected file'));
          reader.readAsText(file);
        });
      }
      if (text.length > 512 * 1024) throw new Error('caption file exceeds the 512 KB limit');
      $('caption-text').value = text;
      const lower = file.name.toLowerCase();
      if (lower.endsWith('.vtt')) $('caption-format').value = 'vtt';
      else if (lower.endsWith('.srt')) $('caption-format').value = 'srt';
      else if (lower.endsWith('.scc')) $('caption-format').value = 'scc';
      else $('caption-format').value = 'auto';
      msg.textContent = `Loaded ${file.name} (${text.length} bytes). Press Save Captions to import it.`;
      msg.className = 'form-msg ok';
      translateTree(msg);
    } catch (err) {
      msg.textContent = `Import failed: ${err.message}`;
      msg.className = 'form-msg bad';
    }
  }

  async function saveChannelCaptionsFromDialog() {
    const id = app.captionPreviewChannelId;
    const msg = $('caption-preview-msg');
    if (!Number.isInteger(id)) return;
    const content = $('caption-text').value;
    const format = $('caption-format').value;
    msg.textContent = '';
    msg.className = 'form-msg';
    if (!content.trim()) {
      msg.textContent = 'Paste caption content or import a WebVTT / SRT file first.';
      msg.className = 'form-msg bad';
      return;
    }
    const button = $('caption-save');
    button.disabled = true;
    try {
      const payload = { content };
      if (format && format !== 'auto') payload.format = format;
      const reply = await fetchJson(`/api/channels/${id}/captions`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (reply && reply.channel) {
        const index = app.channels.findIndex((item) => item && item.id === id);
        if (index >= 0) app.channels[index] = reply.channel;
        app.sig.channels = '';
      }
      app.captionPreviewCues = reply && Array.isArray(reply.cues) ? reply.cues : [];
      $('caption-track-pill').textContent = `${app.captionPreviewCues.length} stored cues`;
      translateTree($('caption-track-pill'));
      msg.textContent = `Saved ${app.captionPreviewCues.length} caption cues for channel #${id}.`;
      msg.className = 'form-msg ok';
      translateTree(msg);
      toast(`Saved ${app.captionPreviewCues.length} caption cues for channel #${id}.`, 'ok');
      await startDialogCaptionPreview();
      renderChannels(true);
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Caption save failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
    }
  }

  async function clearChannelCaptionsFromDialog() {
    const id = app.captionPreviewChannelId;
    const msg = $('caption-preview-msg');
    if (!Number.isInteger(id)) return;
    const button = $('caption-clear');
    button.disabled = true;
    try {
      const reply = await fetchJson(`/api/channels/${id}/captions`, { method: 'DELETE' });
      if (reply && reply.channel) {
        const index = app.channels.findIndex((item) => item && item.id === id);
        if (index >= 0) app.channels[index] = reply.channel;
        app.sig.channels = '';
      }
      app.captionPreviewCues = [];
      $('caption-text').value = '';
      $('caption-track-pill').textContent = 'no captions uploaded';
      translateTree($('caption-track-pill'));
      msg.textContent = `Cleared caption cues for channel #${id}.`;
      msg.className = 'form-msg ok';
      translateTree(msg);
      toast(`Cleared caption cues for channel #${id}.`, 'ok');
      await startDialogCaptionPreview();
      renderChannels(true);
    } catch (err) {
      msg.textContent = `Clear failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Clear captions failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
    }
  }

  async function startDialogCaptionPreview() {
    const id = app.captionPreviewChannelId;
    const msg = $('caption-preview-msg');
    const statePill = $('caption-preview-state');
    if (!Number.isInteger(id)) return;
    stopDialogCaptionPreview();
    msg.textContent = '';
    msg.className = 'form-msg';
    statePill.textContent = 'loading';
    statePill.className = 'pill';
    translateTree(statePill);
    try {
      const preview = await requestChannelPreview(id);
      const cues = preview && Array.isArray(preview.captions) ? preview.captions : [];
      app.captionPreviewCues = cues;
      app.captionPreviewCueSource = preview && preview.cue_source ? preview.cue_source : '';
      applyCaptionVideoPreview('caption-preview-video', 'caption-preview-video-note', preview);
      $('caption-preview-url').value = `${location.origin || ''}${(preview && preview.path) || `/live/captions/local/${id}`}`;
      statePill.textContent = preview && preview.captioning
        ? `previewing · ${cues.length} cue${cues.length === 1 ? '' : 's'}`
        : 'captioning disabled';
      statePill.className = `pill ${preview && preview.captioning ? 'pill-ok' : 'pill-quiet'}`;
      translateTree(statePill);
      if (cues.length) {
        applyCueOverlay($('caption-preview-caption'), cues[0]);
      } else {
        applyCueOverlay($('caption-preview-caption'), null);
        $('caption-preview-caption').textContent = preview && preview.captioning
          ? 'Captioning is enabled; no cues yet.'
          : 'Captioning is disabled on this channel.';
        localizeTextNode($('caption-preview-caption').firstChild);
      }
      renderCaptionCueList('caption-preview-cue-list', cues, (index) => {
        const cue = app.captionPreviewCues[index];
        if (!cue) return;
        applyCueOverlay($('caption-preview-caption'), cue);
        for (const item of document.querySelectorAll('#caption-preview-cue-list li')) item.classList.toggle('is-current', Number(item.dataset.cueIndex) === index);
      });
      renderCaptionTimeline($('caption-preview-timeline'), cues);
      translateTree($('dialog-caption-preview'));
      if (cues.length > 1) {
        let index = 0;
        const cycle = () => {
          if (!app.captionPreviewCues.length) return;
          const cue = app.captionPreviewCues[index % app.captionPreviewCues.length];
          const current = index % app.captionPreviewCues.length;
          applyCueOverlay($('caption-preview-caption'), cue);
          for (const item of document.querySelectorAll('#caption-preview-cue-list li')) item.classList.toggle('is-current', Number(item.dataset.cueIndex) === current);
          index += 1;
          const delay = Math.max(1500, Math.min(9000, (Number(cue.end_ms) - Number(cue.start_ms)) || 2500));
          app.captionDialogTimer = setTimeout(cycle, delay);
        };
        const firstDelay = Math.max(1500, Math.min(9000, (Number(cues[0].end_ms) - Number(cues[0].start_ms)) || 2500));
        app.captionDialogTimer = setTimeout(cycle, firstDelay);
      }
    } catch (err) {
      statePill.textContent = 'error';
      statePill.className = 'pill pill-bad';
      translateTree(statePill);
      msg.textContent = `Preview failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Caption preview failed — ${err.message}`, 'error');
    }
  }

  function stopCaptionPreview() {
    if (app.captionTimer) {
      clearInterval(app.captionTimer);
      clearTimeout(app.captionTimer);
      app.captionTimer = null;
    }
    stopDialogCaptionPreview();
  }

  async function showCaptionsScreen(machine, channelId) {
    if (!app.session) { location.replace(SIGNIN_HASH); return; }
    stopCaptionPreview();
    app.view = 'captions';
    app.screen = 'captions';
    app.captionMuted = false;
    closeMenus();
    $('view-signin').hidden = true;
    $('app-shell').hidden = false;
    for (const link of document.querySelectorAll('.nav-link[data-route]')) {
      link.classList.remove('is-active');
      link.removeAttribute('aria-current');
    }
    for (const section of document.querySelectorAll('[data-screen]')) section.hidden = true;
    $('screen-captions').hidden = false;
    $('captions-route-label').textContent = `/live/captions/${machine}/${channelId}`;
    $('captions-title').textContent = `Captions · Channel #${channelId}`;
    $('captions-channel-pill').textContent = `Channel #${channelId}`;
    $('captions-state').textContent = 'idle';
    $('captions-state').className = 'pill pill-quiet';
    setLocalizedText('captions-overlay', 'Press StartPreview to request the captioning preview.');
    $('captions-cue-list').replaceChildren();
    $('captions-msg').textContent = '';
    $('captions-msg').className = 'form-msg';
    $('captions-progress-bar').style.width = '0%';
    $('captions-mute').textContent = 'Mute';
    $('captions-mute').setAttribute('aria-pressed', 'false');
    $('captions-mute').classList.remove('is-on');
    app.captions = { machine, channelId, data: null, cues: [] };
    applyCaptionVideoPreview('captions-video', 'captions-video-note', null);
    document.title = `Captions · Channel #${channelId} · OpenCapture Stream`;
    const channel = app.channels.find((item) => item && item.id === channelId);
    if (channel) $('captions-streams').textContent = `${channel.video_stream || 'video-0'} · ${channel.audio_stream || 'audio-0'}`;
    translateTree($('screen-captions'));
    window.scrollTo(0, 0);
    await startCaptionPreview();
  }

  async function startCaptionPreview() {
    const state = app.captions;
    if (!Number.isInteger(state.channelId)) return;
    const channel = app.channels.find((item) => item && item.id === state.channelId);
    const msg = $('captions-msg');
    const statePill = $('captions-state');
    stopCaptionPreview();
    statePill.textContent = 'loading';
    statePill.className = 'pill';
    translateTree(statePill);
    msg.textContent = '';
    msg.className = 'form-msg';
    if (channel) $('captions-channel-pill').textContent = `Channel #${channel.id} · ${String(channel.name ?? '')}`;
    try {
      const preview = await requestChannelPreview(state.channelId);
      if (app.view !== 'captions' || app.captions.channelId !== state.channelId) return;
      app.captions.data = preview;
      app.captions.cues = preview && Array.isArray(preview.captions) ? preview.captions : [];
      app.captions.cueSource = preview && preview.cue_source ? preview.cue_source : '';
      applyCaptionVideoPreview('captions-video', 'captions-video-note', preview);
      const cues = app.captions.cues;
      statePill.textContent = preview && preview.captioning
        ? (cues.length ? `previewing · ${cues.length} cue${cues.length === 1 ? '' : 's'}` : 'captioning on')
        : 'captioning off';
      statePill.className = `pill ${preview && preview.captioning ? 'pill-ok' : 'pill-quiet'}`;
      translateTree(statePill);
      $('captions-route-label').textContent = (preview && preview.path) || `/live/captions/${state.machine}/${state.channelId}`;
      $('captions-streams').textContent = `${(preview && preview.video_stream) || 'video-0'} · ${(preview && preview.audio_stream) || 'audio-0'}`;
      const selectCue = (index, fromClick) => {
        const cue = app.captions.cues[index];
        if (!cue) return;
        applyCueOverlay($('captions-overlay'), cue);
        for (const item of document.querySelectorAll('#captions-cue-list li')) item.classList.toggle('is-current', Number(item.dataset.cueIndex) === index);
        const total = Math.max(Number(app.captions.cues[app.captions.cues.length - 1].end_ms) || 4000, 4000);
        const elapsed = Number(cue.start_ms) || 0;
        $('captions-progress-bar').style.width = `${Math.min(100, Math.round((elapsed / total) * 100))}%`;
        if (fromClick) {
          app.captionCueIndex = index + 1;
        }
      };
      renderCaptionCueList('captions-cue-list', cues, (index) => selectCue(index, true));
      if (!cues.length) {
        setLocalizedText('captions-overlay', preview && preview.captioning ? 'Captioning is enabled; no caption cues returned yet.' : 'Captioning is disabled on this channel. Enable it in Configure Channel.');
        $('captions-progress-bar').style.width = '0%';
        return;
      }
      app.captionCueIndex = 0;
      const cycle = () => {
        const list = app.captions.cues;
        if (!list.length || app.view !== 'captions') return;
        const index = app.captionCueIndex % list.length;
        selectCue(index, false);
        app.captionCueIndex += 1;
        const cue = list[index];
        const delay = Math.max(1500, Math.min(5000, (Number(cue.end_ms) - Number(cue.start_ms)) || 2500));
        app.captionTimer = setTimeout(cycle, delay);
      };
      cycle();
    } catch (err) {
      statePill.textContent = 'error';
      statePill.className = 'pill pill-bad';
      translateTree(statePill);
      msg.textContent = `Preview failed: ${err.message}`;
      msg.className = 'form-msg bad';
    }
  }

  /* ---------- Schedules ---------- */

  function dateKeyFromMs(ms) {
    const date = new Date(ms);
    if (Number.isNaN(date.getTime())) return '';
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
  }

  function todayDateKey() {
    return dateKeyFromMs(Date.now());
  }

  function parseLocalDateTimeMs(dateText, timeText) {
    if (!dateText) return NaN;
    const time = timeText || '00:00';
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateText);
    const timeMatch = /^(\d{2}):(\d{2})/.exec(time);
    if (!match || !timeMatch) return NaN;
    const date = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(timeMatch[1]), Number(timeMatch[2]), 0, 0);
    return date.getTime();
  }

  /* ---------- IANA timezone helpers (DST-aware wall-clock <-> UTC ms in the browser) ---------- */

  const FALLBACK_TIMEZONES = [
    'UTC', 'Pacific/Honolulu', 'America/Anchorage', 'America/Los_Angeles', 'America/Phoenix',
    'America/Denver', 'America/Chicago', 'America/Mexico_City', 'America/New_York', 'America/Toronto',
    'America/Halifax', 'America/St_Johns', 'America/Sao_Paulo', 'America/Argentina/Buenos_Aires',
    'Atlantic/Azores', 'Europe/London', 'Europe/Dublin', 'Europe/Lisbon', 'Europe/Paris', 'Europe/Berlin',
    'Europe/Madrid', 'Europe/Rome', 'Europe/Amsterdam', 'Europe/Brussels', 'Europe/Zurich', 'Europe/Vienna',
    'Europe/Prague', 'Europe/Warsaw', 'Europe/Stockholm', 'Europe/Oslo', 'Europe/Copenhagen',
    'Europe/Helsinki', 'Europe/Athens', 'Europe/Istanbul', 'Europe/Moscow', 'Africa/Cairo',
    'Africa/Lagos', 'Africa/Johannesburg', 'Africa/Nairobi', 'Asia/Jerusalem', 'Asia/Riyadh',
    'Asia/Dubai', 'Asia/Karachi', 'Asia/Kolkata', 'Asia/Kathmandu', 'Asia/Dhaka', 'Asia/Bangkok',
    'Asia/Jakarta', 'Asia/Singapore', 'Asia/Hong_Kong', 'Asia/Taipei', 'Asia/Shanghai', 'Asia/Seoul',
    'Asia/Tokyo', 'Australia/Perth', 'Australia/Adelaide', 'Australia/Darwin', 'Australia/Brisbane',
    'Australia/Sydney', 'Australia/Melbourne', 'Pacific/Auckland', 'Pacific/Fiji', 'Pacific/Chatham',
  ];

  function availableTimezones() {
    try {
      if (typeof Intl !== 'undefined' && typeof Intl.supportedValuesOf === 'function') {
        const zones = Intl.supportedValuesOf('timeZone');
        if (Array.isArray(zones) && zones.length > 0) return zones;
      }
    } catch (_) { /* fall back to the curated list */ }
    return FALLBACK_TIMEZONES;
  }

  function ensureTimezoneOptions(selected) {
    const select = $('event-timezone');
    if (!select) return;
    if (select.dataset.populated !== '1') {
      const frag = document.createDocumentFragment();
      const legacy = document.createElement('option');
      legacy.value = '';
      legacy.textContent = 'Fixed UTC offset (legacy)';
      frag.append(legacy);
      for (const zone of availableTimezones()) {
        const option = document.createElement('option');
        option.value = zone;
        option.textContent = zone;
        frag.append(option);
      }
      select.append(frag);
      select.dataset.populated = '1';
    }
    if (selected && !Array.from(select.options).some((option) => option.value === selected)) {
      const option = document.createElement('option');
      option.value = selected;
      option.textContent = selected;
      select.append(option);
    }
  }

  const TZ_FORMATTERS = new Map();
  function tzPartsAt(utcMs, timeZone) {
    let dtf = TZ_FORMATTERS.get(timeZone);
    if (!dtf) {
      dtf = new Intl.DateTimeFormat('en-US', {
        timeZone, year: 'numeric', month: '2-digit', day: '2-digit',
        hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
      });
      TZ_FORMATTERS.set(timeZone, dtf);
    }
    const parts = {};
    for (const part of dtf.formatToParts(new Date(utcMs))) {
      if (part.type) parts[part.type] = part.value;
    }
    const hour = Number(parts.hour === '24' ? '0' : parts.hour);
    return {
      year: Number(parts.year), month: Number(parts.month), day: Number(parts.day),
      hour, minute: Number(parts.minute), second: Number(parts.second),
    };
  }

  function tzWallMsAt(utcMs, timeZone) {
    const p = tzPartsAt(utcMs, timeZone);
    return Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second);
  }

  function tzOffsetAtMs(utcMs, timeZone) {
    return tzWallMsAt(utcMs, timeZone) - Math.floor(utcMs / 1000) * 1000;
  }

  /** Resolve a local wall-clock timestamp (as if UTC ms) in an IANA zone to UTC ms.
   * Ambiguous fall-back times pick the earliest instant; spring-forward gaps map
   * to the first valid instant after the gap (matching the server resolver). */
  function zonedWallToUtcMs(wallMs, timeZone) {
    if (!timeZone || !Number.isFinite(wallMs)) return NaN;
    try {
      const before = wallMs - tzOffsetAtMs(wallMs - 86400000, timeZone);
      const after = wallMs - tzOffsetAtMs(wallMs + 86400000, timeZone);
      const candidates = before === after ? [before] : [before, after];
      const exact = candidates.filter((candidate) => tzWallMsAt(candidate, timeZone) === wallMs);
      if (exact.length) return Math.min(...exact);
      // Nonexistent wall time (spring-forward gap): first UTC instant whose
      // local wall clock is at or after the nominal wall time.
      let lo = Math.min(before, after) - 3600000;
      let hi = Math.max(before, after) + 3600000;
      if (tzWallMsAt(lo, timeZone) >= wallMs) return lo;
      for (let i = 0; i < 48; i += 1) {
        const mid = Math.floor((lo + hi) / 2);
        if (tzWallMsAt(mid, timeZone) >= wallMs) hi = mid;
        else lo = mid;
      }
      return hi;
    } catch (_) {
      return NaN;
    }
  }

  function wallTextToWallMs(text) {
    const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(String(text || ''));
    if (!match) return NaN;
    return Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(match[4]), Number(match[5]), 0, 0);
  }

  function wallDateToWallMs(dateText, timeText) {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(dateText || ''));
    const time = /^(\d{2}):(\d{2})/.exec(timeText || '00:00');
    if (!match || !time) return NaN;
    return Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(time[1]), Number(time[2]), 0, 0);
  }

  /** Convert a datetime-local string to UTC ms using an IANA zone or legacy fixed offset. */
  function wallTextToMsZoned(text, timeZone, offsetMinutes) {
    if (timeZone) return zonedWallToUtcMs(wallTextToWallMs(text), timeZone);
    return parseWallDateTimeMs(text, offsetMinutes);
  }

  function wallDateToMsZoned(dateText, timeText, timeZone, offsetMinutes) {
    if (timeZone) return zonedWallToUtcMs(wallDateToWallMs(dateText, timeText), timeZone);
    return wallDateToMs(dateText, timeText, offsetMinutes);
  }

  function msToWallTextZoned(ms, timeZone, offsetMinutes) {
    if (timeZone && Number.isFinite(Number(ms))) {
      const p = tzPartsAt(Number(ms), timeZone);
      const pad = (value) => String(value).padStart(2, '0');
      return `${p.year}-${pad(p.month)}-${pad(p.day)}T${pad(p.hour)}:${pad(p.minute)}`;
    }
    return formatWallDateTime(ms, offsetMinutes);
  }

  function msToWallDateZoned(ms, timeZone, offsetMinutes) {
    if (timeZone && Number.isFinite(Number(ms))) {
      const p = tzPartsAt(Number(ms), timeZone);
      const pad = (value) => String(value).padStart(2, '0');
      return `${p.year}-${pad(p.month)}-${pad(p.day)}`;
    }
    return wallDateKey(ms, offsetMinutes);
  }

  function syncEventMonthlyFields() {
    const fields = $('event-monthly-fields');
    if (!fields) return;
    const monthly = $('event-schedule').value === 'Monthly';
    const mode = $('event-monthly-mode').value || 'anchor_day';
    fields.hidden = !monthly;
    const ordinalField = $('event-ordinal-field');
    const dayField = $('event-month-day-field');
    if (ordinalField) ordinalField.hidden = !(monthly && mode === 'nth_weekday');
    if (dayField) dayField.hidden = !(monthly && mode === 'anchor_day');
  }

  function scheduleChannelOptions(select, selectedId) {
    if (!select) return;
    const current = selectedId !== undefined ? selectedId : (select.value ? Number(select.value) : null);
    if (!app.channelsLoaded) {
      select.replaceChildren(el('option', { value: '' }, 'Channels unavailable'));
      return;
    }
    if (app.channels.length === 0) {
      select.replaceChildren(el('option', { value: '' }, 'No channels configured'));
      return;
    }
    const options = app.channels.map((channel) => el('option', { value: String(channel.id) }, `#${channel.id} · ${String(channel.name ?? '')}`));
    select.replaceChildren(...options);
    if (Number.isInteger(current) && app.channels.some((channel) => channel.id === current)) {
      select.value = String(current);
    } else if (app.selectedChannel !== null && app.channels.some((channel) => channel.id === app.selectedChannel)) {
      select.value = String(app.selectedChannel);
    } else {
      select.value = String(app.channels[0].id);
    }
  }

  function openScheduleDialog() {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
    if (!app.selectedScheduleDate) app.selectedScheduleDate = todayDateKey();
    if (!$('schedule-date').value) $('schedule-date').value = app.selectedScheduleDate;
    if (!$('schedule-time').value) $('schedule-time').value = '12:00';
    scheduleChannelOptions($('schedule-channel'), app.selectedChannel);
    scheduleChannelOptions($('event-channel'), app.selectedChannel);
    $('schedule-msg').textContent = '';
    $('schedule-msg').className = 'form-msg';
    renderSchedules(true);
    renderCalendar();
    openDialog('dialog-schedule');
  }

  function shiftCalendarMonth(delta) {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
    app.calendarMonth = new Date(app.calendarMonth.getFullYear(), app.calendarMonth.getMonth() + delta, 1);
    renderCalendar();
  }

  function selectCalendarDate(key) {
    app.selectedScheduleDate = key;
    $('schedule-date').value = key;
    const parts = key.split('-').map(Number);
    if (parts.length === 3 && parts.every(Number.isFinite)) {
      app.calendarMonth = new Date(parts[0], parts[1] - 1, 1);
    }
    renderCalendar();
  }

  function updateSelectedDateNote() {
    const note = $('calendar-selected-note');
    if (!note) return;
    if (!app.selectedScheduleDate) {
      note.textContent = 'Click a day to select it.';
      return;
    }
    const count = app.schedules.filter((schedule) => dateKeyFromMs(schedule.start_ms) === app.selectedScheduleDate).length;
    note.textContent = `Selected ${app.selectedScheduleDate} · ${count} scheduled stream${count === 1 ? '' : 's'}.`;
  }

  function renderCalendar() {
    const first = app.calendarMonth || new Date(new Date().getFullYear(), new Date().getMonth(), 1);
    const year = first.getFullYear();
    const month = first.getMonth();
    let title;
    try {
      title = first.toLocaleDateString([], { month: 'long', year: 'numeric' });
    } catch (_) {
      title = `${year}-${String(month + 1).padStart(2, '0')}`;
    }
    $('calendar-title').textContent = title;

    const grid = $('calendar-grid');
    const cells = [];
    for (const label of ['S', 'M', 'T', 'W', 'T', 'F', 'S']) {
      cells.push(el('span', { class: 'cal-weekday', role: 'columnheader', text: label }));
    }
    const startWeekday = new Date(year, month, 1).getDay();
    const todayKey = todayDateKey();
    for (let i = 0; i < 42; i += 1) {
      const date = new Date(year, month, 1 - startWeekday + i);
      const key = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
      const daySchedules = app.schedules.filter((schedule) => dateKeyFromMs(schedule.start_ms) === key);
      const classes = ['cal-day'];
      if (date.getMonth() !== month) classes.push('is-outside');
      if (key === todayKey) classes.push('is-today');
      if (key === app.selectedScheduleDate) classes.push('is-selected');
      if (daySchedules.length > 0) classes.push('has-schedule');
      cells.push(el('button', {
        type: 'button',
        class: classes.join(' '),
        role: 'gridcell',
        'data-date': key,
        text: String(date.getDate()),
        title: `${date.toDateString()}${daySchedules.length ? ` · ${daySchedules.length} scheduled` : ''}`,
        'aria-label': date.toDateString(),
        'aria-pressed': key === app.selectedScheduleDate ? 'true' : 'false',
        onclick: () => selectCalendarDate(key),
      }));
    }
    grid.replaceChildren(...cells);
    updateSelectedDateNote();
  }

  function formatScheduleTime(ms) {
    const date = new Date(ms);
    if (Number.isNaN(date.getTime())) return String(ms);
    try {
      return date.toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
    } catch (_) {
      return date.toISOString();
    }
  }

  function renderSchedules(force = false) {
    const sig = JSON.stringify({
      loaded: app.schedulesLoaded,
      error: app.schedulesError,
      schedules: app.schedules,
      selectedDate: app.selectedScheduleDate,
      channels: app.channels,
      channelsLoaded: app.channelsLoaded,
    });
    if (!force && sig === app.sig.schedules) return;
    app.sig.schedules = sig;

    const list = $('scheduled-list');
    const empty = $('scheduled-empty');
    if (!app.schedulesLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Schedules unavailable — ${app.schedulesError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.schedules.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      const sorted = [...app.schedules].sort((a, b) => (Number(a.start_ms) || 0) - (Number(b.start_ms) || 0));
      list.replaceChildren(...sorted.map((schedule) => {
        const channel = app.channels.find((item) => item && item.id === schedule.channel_id);
        const channelName = channel ? String(channel.name ?? '') : `Channel #${schedule.channel_id}`;
        const note = typeof schedule.note === 'string' && schedule.note.trim() ? schedule.note : 'Channel activation';
        const title = typeof schedule.title === 'string' && schedule.title.trim() ? schedule.title : note;
        const endText = schedule.end_ms ? ` → ${formatScheduleTime(schedule.end_ms)}` : '';
        return el('li', { class: 'entity-item scheduled-item' },
          el('div', { class: 'scheduled-main' },
            el('span', { class: 'entity-row' },
              el('span', { class: 'entity-name', text: title }),
              el('span', { class: 'pill pill-quiet', text: scheduleRecurrence(schedule) }),
              schedule.fired ? el('span', { class: 'pill', text: 'fired' }) : null),
            el('span', { class: 'entity-sub', text: `${formatScheduleTime(schedule.start_ms)}${endText} · ${channelName} (#${schedule.channel_id}) · schedule #${schedule.id}` }),
            el('span', { class: 'entity-sub', text: scheduleEventSummary(schedule) })),
          el('div', { class: 'scheduled-actions' },
            el('button', {
              class: 'btn btn-sm',
              type: 'button',
              title: `Copy schedule #${schedule.id}`,
              onclick: () => openEventDialog(schedule, true),
            }, 'Copy'),
            el('button', {
              class: 'btn btn-sm',
              type: 'button',
              title: `Edit schedule #${schedule.id}`,
              onclick: () => openEventDialog(schedule, false),
            }, 'Edit'),
            el('button', {
              class: 'btn btn-sm btn-danger',
              type: 'button',
              title: `Delete schedule #${schedule.id}`,
              onclick: () => deleteSchedule(schedule.id),
            }, 'Delete')));
      }));
    }
    scheduleChannelOptions($('schedule-channel'));
    scheduleChannelOptions($('event-channel'));
    if ($('dialog-schedule').open) renderCalendar();
    if (currentLang() !== 'en') translateTree($('dialog-schedule'));
  }

  async function handleScheduleSubmit(event) {
    event.preventDefault();
    const msg = $('schedule-msg');
    msg.className = 'form-msg';
    const channelId = Number($('schedule-channel').value);
    const date = $('schedule-date').value;
    const time = $('schedule-time').value;
    const note = $('schedule-note').value.trim();
    if (!Number.isInteger(channelId) || channelId <= 0) {
      msg.textContent = 'Select a channel first.';
      msg.className = 'form-msg bad';
      return;
    }
    const startMs = parseLocalDateTimeMs(date, time);
    if (!Number.isFinite(startMs) || startMs <= 0) {
      msg.textContent = 'Pick a valid date and time.';
      msg.className = 'form-msg bad';
      return;
    }
    const payload = { channel_id: channelId, start_ms: startMs };
    if (note) payload.note = note;
    const button = $('schedule-save');
    button.disabled = true;
    try {
      const reply = await fetchJson('/api/schedules', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      const id = reply && reply.id;
      $('schedule-note').value = '';
      app.selectedScheduleDate = dateKeyFromMs(startMs);
      msg.textContent = `Schedule #${id} saved for ${formatScheduleTime(startMs)}.`;
      msg.className = 'form-msg ok';
      toast(`Schedule #${id} saved.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Schedule save failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
    }
  }

  async function deleteSchedule(id) {
    try {
      await fetchJson(`/api/schedules/${id}`, { method: 'DELETE' });
      toast(`Schedule #${id} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove schedule failed — ${err.message}`, 'error');
    }
  }

  function scheduleRecurrence(schedule) {
    const rec = String(schedule && schedule.recurrence ? schedule.recurrence : 'once').toLowerCase();
    return { once: 'Once', daily: 'Daily', weekly: 'Weekly', monthly: 'Monthly' }[rec] || 'Once';
  }

  function scheduleEventSummary(schedule) {
    const parts = [scheduleRecurrence(schedule)];
    const days = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
    if (schedule.recurrence === 'monthly') {
      const mode = schedule.monthly_mode || 'anchor_day';
      if (mode === 'nth_weekday') {
        const ordinal = Number(schedule.ordinal) || 1;
        const label = ordinal === -1 ? 'last weekday' : (ordinal < 0 ? `${Math.abs(ordinal)}th-last weekday` : (ordinal === 1 ? '1st' : ordinal === 2 ? '2nd' : ordinal === 3 ? '3rd' : `${ordinal}th`) + ' weekday');
        parts.push(label);
      } else if (mode === 'all_matching_weekdays') {
        parts.push('all matching weekdays');
      } else if (schedule.month_day) {
        parts.push(`anchor day ${schedule.month_day}`);
      }
    }
    if (Array.isArray(schedule.weekdays) && schedule.weekdays.length) {
      parts.push(schedule.weekdays.map((day) => days[Number(day)] || '?').join(', '));
    }
    if (schedule.time_start || schedule.time_end) {
      parts.push(`event time ${schedule.time_start || '00:00'}–${schedule.time_end || '23:59'}`);
    }
    if (schedule.range_start_ms || schedule.range_end_ms) {
      parts.push(`range ${schedule.range_start_ms ? dateKeyFromMs(schedule.range_start_ms) : '…'} → ${schedule.range_end_ms ? dateKeyFromMs(schedule.range_end_ms) : '…'}`);
    }
    if (typeof schedule.timezone === 'string' && schedule.timezone) {
      parts.push(`${schedule.timezone}${Number.isFinite(Number(schedule.start_ms)) ? ` (${msToWallTextZoned(Number(schedule.start_ms), schedule.timezone, 0).replace('T', ' ')})` : ''}`);
    } else if (Number.isFinite(Number(schedule.tz_offset_minutes)) && Number(schedule.tz_offset_minutes) !== 0) {
      parts.push(offsetLabel(Number(schedule.tz_offset_minutes)));
    }
    if (schedule.end_ms) parts.push(`ends ${formatScheduleTime(schedule.end_ms)}`);
    return parts.join(' · ');
  }

  function offsetLabel(offsetMinutes) {
    const value = Number(offsetMinutes) || 0;
    const sign = value >= 0 ? '+' : '-';
    const abs = Math.abs(value);
    return `UTC${sign}${String(Math.floor(abs / 60)).padStart(2, '0')}:${String(abs % 60).padStart(2, '0')}`;
  }

  function formatWallDateTime(ms, offsetMinutes) {
    const wall = new Date(Number(ms) + (Number(offsetMinutes) || 0) * 60000);
    const pad = (value) => String(value).padStart(2, '0');
    return `${wall.getUTCFullYear()}-${pad(wall.getUTCMonth() + 1)}-${pad(wall.getUTCDate())}T${pad(wall.getUTCHours())}:${pad(wall.getUTCMinutes())}`;
  }

  function wallDateKey(ms, offsetMinutes) {
    const wall = new Date(Number(ms) + (Number(offsetMinutes) || 0) * 60000);
    const pad = (value) => String(value).padStart(2, '0');
    return `${wall.getUTCFullYear()}-${pad(wall.getUTCMonth() + 1)}-${pad(wall.getUTCDate())}`;
  }

  function parseWallDateTimeMs(text, offsetMinutes) {
    const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(String(text || ''));
    if (!match) return NaN;
    const wall = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(match[4]), Number(match[5]), 0, 0);
    return wall - (Number(offsetMinutes) || 0) * 60000;
  }

  function wallDateToMs(dateText, timeText, offsetMinutes) {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(dateText || ''));
    if (!match) return NaN;
    const time = /^(\d{2}):(\d{2})/.exec(timeText || '00:00');
    if (!time) return NaN;
    const wall = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(time[1]), Number(time[2]), 0, 0);
    return wall - (Number(offsetMinutes) || 0) * 60000;
  }

  function openEventDialog(schedule, copy = false) {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
    const existing = schedule && schedule.start_ms ? schedule : null;
    const editing = Boolean(existing && !copy);
    app.editingScheduleId = editing ? existing.id : null;
    const tz = existing && Number.isFinite(Number(existing.tz_offset_minutes)) ? Number(existing.tz_offset_minutes) : -new Date().getTimezoneOffset();
    const tzName = existing && typeof existing.timezone === 'string' ? existing.timezone : '';
    app.eventTzOffset = tz;
    app.eventTzName = tzName;
    ensureTimezoneOptions(tzName);
    $('event-timezone').value = tzName;
    const selectedDate = $('schedule-date').value || app.selectedScheduleDate || todayDateKey();
    scheduleChannelOptions($('event-channel'), existing ? existing.channel_id : app.selectedChannel);
    const now = new Date();
    const pad = (value) => String(value).padStart(2, '0');
    const defaultStartValue = `${selectedDate}T${pad(now.getHours())}:${pad(now.getMinutes())}`;
    const defaultStartMs = wallTextToMsZoned(defaultStartValue, tzName, tz);
    const defaultEndValue = msToWallTextZoned((Number.isFinite(defaultStartMs) ? defaultStartMs : now.getTime()) + 60 * 60 * 1000, tzName, tz);
    const rec = existing ? scheduleRecurrence(existing) : 'Once';
    $('dialog-channel-event-title').textContent = editing ? 'Edit Channel Event' : 'Configure Channel Event';
    const startMsExisting = existing ? Number(existing.start_ms) : NaN;
    const startMsForFields = existing ? startMsExisting : defaultStartMs;
    $('event-start').value = existing ? msToWallTextZoned(startMsExisting, tzName, tz) : defaultStartValue;
    $('event-end').value = existing && existing.end_ms
      ? msToWallTextZoned(Number(existing.end_ms), tzName, tz)
      : (existing ? msToWallTextZoned(startMsExisting + 60 * 60 * 1000, tzName, tz) : defaultEndValue);
    let title = existing && typeof existing.title === 'string' ? existing.title : '';
    if (!title && existing && typeof existing.note === 'string') {
      title = existing.note.replace(/^\[[^\]]*\]\s*/, '');
    }
    $('event-title').value = copy && title ? `${title} copy` : title;
    $('event-schedule').value = rec;
    const days = existing && Array.isArray(existing.weekdays) ? existing.weekdays.map(Number) : [];
    for (const box of document.querySelectorAll('[data-event-weekday]')) {
      box.checked = days.includes(Number(box.dataset.eventWeekday));
    }
    const baseMs = Number.isFinite(startMsForFields) ? startMsForFields : now.getTime();
    let startWallHour;
    let startWallMinute;
    let endWallHour;
    let endWallMinute;
    if (tzName) {
      const sp = tzPartsAt(baseMs, tzName);
      const ep = tzPartsAt(baseMs + 60 * 60 * 1000, tzName);
      startWallHour = sp.hour; startWallMinute = sp.minute;
      endWallHour = ep.hour; endWallMinute = ep.minute;
    } else {
      const startWall = new Date(baseMs + tz * 60000);
      const endWall = new Date(baseMs + 60 * 60 * 1000 + tz * 60000);
      startWallHour = startWall.getUTCHours(); startWallMinute = startWall.getUTCMinutes();
      endWallHour = endWall.getUTCHours(); endWallMinute = endWall.getUTCMinutes();
    }
    $('event-time-start').value = existing && existing.time_start ? existing.time_start : `${pad(startWallHour)}:${pad(startWallMinute)}`;
    $('event-time-end').value = existing && existing.time_end ? existing.time_end : `${pad(endWallHour)}:${pad(endWallMinute)}`;
    $('event-range-start').value = existing && existing.range_start_ms
      ? msToWallDateZoned(Number(existing.range_start_ms), tzName, tz)
      : (existing ? msToWallDateZoned(startMsExisting, tzName, tz) : selectedDate);
    if (existing && existing.range_end_ms) {
      $('event-range-end').value = msToWallDateZoned(Number(existing.range_end_ms), tzName, tz);
    } else {
      const baseDateText = existing
        ? msToWallDateZoned(baseMs, tzName, tz)
        : msToWallDateZoned(now.getTime(), tzName, tz);
      const parts = /^(\d{4})-(\d{2})-(\d{2})$/.exec(baseDateText);
      if (parts) {
        const rangeEnd = new Date(Date.UTC(Number(parts[1]), Number(parts[2]) - 1, Number(parts[3]) + 30));
        $('event-range-end').value = `${rangeEnd.getUTCFullYear()}-${pad(rangeEnd.getUTCMonth() + 1)}-${pad(rangeEnd.getUTCDate())}`;
      }
    }
    const monthlyMode = existing && typeof existing.monthly_mode === 'string' ? existing.monthly_mode : 'anchor_day';
    const modeSelect = $('event-monthly-mode');
    modeSelect.value = ['anchor_day', 'nth_weekday', 'all_matching_weekdays'].includes(monthlyMode) ? monthlyMode : 'anchor_day';
    const ordinalSelect = $('event-ordinal');
    const ordinalText = existing && existing.ordinal !== null && existing.ordinal !== undefined ? String(existing.ordinal) : '1';
    if (Array.from(ordinalSelect.options).some((option) => option.value === ordinalText)) ordinalSelect.value = ordinalText;
    else ordinalSelect.value = '1';
    $('event-month-day').value = existing && existing.month_day !== null && existing.month_day !== undefined ? String(existing.month_day) : '';
    syncEventMonthlyFields();
    $('event-msg').textContent = '';
    openDialog('dialog-channel-event');
    translateTree($('dialog-channel-event'));
    $('event-title').focus();
  }

  async function handleEventSave() {
    const msg = $('event-msg');
    msg.textContent = '';
    const channelId = Number($('event-channel').value);
    if (!Number.isInteger(channelId) || channelId <= 0) {
      msg.textContent = 'Select a channel first.';
      return;
    }
    const scheduleType = $('event-schedule').value;
    const weekdayIndexes = [];
    const names = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
    for (const box of document.querySelectorAll('[data-event-weekday]')) {
      if (box.checked) {
        const index = Number(box.dataset.eventWeekday);
        if (Number.isInteger(index) && names[index]) weekdayIndexes.push(index);
      }
    }
    weekdayIndexes.sort((a, b) => a - b);
    const startText = $('event-start').value;
    const endText = $('event-end').value;
    const rangeStart = $('event-range-start').value;
    const rangeEnd = $('event-range-end').value;
    const timeStart = $('event-time-start').value;
    const timeEnd = $('event-time-end').value;
    const tzSelect = $('event-timezone');
    const timeZone = tzSelect ? tzSelect.value : '';
    const tz = Number.isInteger(app.eventTzOffset) ? app.eventTzOffset : -new Date().getTimezoneOffset();
    let startMs = startText ? wallTextToMsZoned(startText, timeZone, tz) : NaN;
    let endMs = startText && endText ? wallTextToMsZoned(endText, timeZone, tz) : NaN;
    if (!Number.isFinite(startMs) && (rangeStart || timeStart)) {
      startMs = wallDateToMsZoned(rangeStart || todayDateKey(), timeStart || '00:00', timeZone, tz);
      if (rangeEnd || timeEnd) {
        endMs = wallDateToMsZoned(rangeEnd || rangeStart || todayDateKey(), timeEnd || timeStart || '00:00', timeZone, tz);
      }
    }
    if (rangeStart && rangeEnd && rangeEnd < rangeStart) {
      msg.textContent = 'Invalid range.';
      return;
    }
    if (!Number.isFinite(startMs) || startMs <= 0) {
      msg.textContent = 'Enter a valid start date/time.';
      return;
    }
    if (Number.isFinite(endMs) && endMs <= startMs) {
      msg.textContent = 'Invalid range.';
      return;
    }
    const rangeStartMs = rangeStart ? wallDateToMsZoned(rangeStart, '00:00', timeZone, tz) : null;
    const rangeEndMs = rangeEnd ? wallDateToMsZoned(rangeEnd, '23:59', timeZone, tz) : null;
    if (Number.isFinite(rangeStartMs) && Number.isFinite(rangeEndMs) && rangeEndMs < rangeStartMs) {
      msg.textContent = 'Invalid range.';
      return;
    }
    const monthly = scheduleType === 'Monthly';
    const monthlyMode = monthly ? ($('event-monthly-mode').value || 'anchor_day') : 'anchor_day';
    const ordinal = Number($('event-ordinal').value) || 1;
    const monthDayText = $('event-month-day').value.trim();
    if (monthly) {
      if (monthlyMode === 'nth_weekday' && weekdayIndexes.length > 1) {
        msg.textContent = 'Nth weekday mode allows one weekday.';
        return;
      }
      if (monthlyMode === 'all_matching_weekdays' && weekdayIndexes.length === 0) {
        msg.textContent = 'Select at least one weekday for all matching weekdays.';
        return;
      }
      if (monthlyMode === 'anchor_day' && monthDayText) {
        const day = Number(monthDayText);
        if (!Number.isInteger(day) || day < 1 || day > 31) {
          msg.textContent = 'Anchor day must be an integer from 1 to 31.';
          return;
        }
      }
    }
    // The stored legacy offset is derived from the start instant in the chosen zone.
    const effectiveOffset = timeZone ? Math.round(tzOffsetAtMs(startMs, timeZone) / 60000) : tz;
    const title = $('event-title').value.trim();
    const recurrence = scheduleType.toLowerCase();
    const dayLabels = weekdayIndexes.map((index) => names[index]);
    let prefix = `[${scheduleType}`;
    if (monthly && monthlyMode === 'nth_weekday') prefix += ` nth ${ordinal}`;
    else if (monthly && monthlyMode === 'all_matching_weekdays') prefix += ' all-weekdays';
    if (dayLabels.length) prefix += ` ${dayLabels.join(',')}`;
    prefix += ']';
    const channel = app.channels.find((item) => item && item.id === channelId);
    const fallbackTitle = channel ? String(channel.name ?? '') : `Channel #${channelId}`;
    const note = `${prefix} ${title || fallbackTitle}`.trim();
    const payload = {
      channel_id: channelId,
      start_ms: startMs,
      note,
      recurrence,
      weekdays: weekdayIndexes,
      timezone: timeZone || null,
      tz_offset_minutes: effectiveOffset,
      end_ms: Number.isFinite(endMs) ? endMs : null,
      range_start_ms: Number.isFinite(rangeStartMs) ? rangeStartMs : null,
      range_end_ms: Number.isFinite(rangeEndMs) ? rangeEndMs : null,
      time_start: timeStart || null,
      time_end: timeEnd || null,
      title: title || null,
    };
    if (monthly) {
      payload.monthly_mode = monthlyMode;
      if (monthlyMode === 'nth_weekday') {
        payload.ordinal = ordinal;
        payload.month_day = null;
      } else if (monthlyMode === 'all_matching_weekdays') {
        payload.ordinal = null;
        payload.month_day = null;
      } else {
        payload.ordinal = null;
        payload.month_day = monthDayText ? Number(monthDayText) : null;
      }
    } else {
      payload.monthly_mode = 'anchor_day';
      payload.ordinal = null;
    }
    const editing = Number.isInteger(app.editingScheduleId);
    const save = $('event-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/schedules/${app.editingScheduleId}`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/schedules', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const id = editing ? app.editingScheduleId : (reply && reply.id);
      app.selectedScheduleDate = msToWallDateZoned(startMs, timeZone, effectiveOffset);
      $('schedule-date').value = app.selectedScheduleDate;
      if (startMs) {
        const d = new Date(startMs);
        app.calendarMonth = new Date(d.getFullYear(), d.getMonth(), 1);
      }
      closeDialog('dialog-channel-event');
      toast(editing ? `Scheduled event #${id} updated.` : `Scheduled event #${id} saved.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Event save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  /* ---------- Workers (two live panels: Encoders + Workers diagnostics) ---------- */

  function fillWorkerPanel(pillId, activeId, idleId, totalId, listId, emptyId, text, loaded) {
    $(pillId).textContent = text.pill;
    $(activeId).textContent = text.active;
    $(idleId).textContent = text.idle;
    $(totalId).textContent = text.total;

    const list = $(listId);
    const empty = $(emptyId);
    if (!loaded) {
      list.replaceChildren();
      empty.hidden = false;
      empty.replaceChildren(el('strong', { text: 'Workers unavailable' }), app.workersError || 'The service did not answer. Retrying every 1.5 s.');
      return;
    }
    const workers = app.workers.workers;
    if (workers.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
      empty.replaceChildren(
        el('strong', { text: 'No worker slots yet' }),
        'Every channel owns three slots — Program, Encode and Preview — shown here as soon as a channel exists.',
      );
      return;
    }
    empty.hidden = true;

    const groups = [];
    const byKey = new Map();
    for (const row of workers) {
      const key = String(row.channel_id);
      let group = byKey.get(key);
      if (!group) {
        group = { id: row.channel_id, name: row.channel_name, rows: [] };
        byKey.set(key, group);
        groups.push(group);
      }
      group.rows.push(row);
    }

    list.replaceChildren(...groups.map((group) => {
      const running = group.rows.filter((row) => row.running).length;
      return el('li', { class: 'worker-group' },
        el('div', { class: 'worker-group-head' },
          el('span', {}, el('span', { class: 'chan-id', text: `#${group.id}` }), String(group.name ?? '')),
          el('span', { class: 'worker-pill', text: `${running}/${group.rows.length} running` })),
        el('ul', {}, ...group.rows.map((row) => {
          const on = Boolean(row.running);
          return el('li', { class: `worker-row ${on ? 'on' : 'off'}` },
            el('span', { class: 'worker-kind' },
              el('span', { class: 'worker-dot', 'aria-hidden': 'true' }),
              capitalize(String(row.kind || ''))),
            el('span', { class: 'worker-state', text: on ? 'running' : 'stopped' }));
        })));
    }));
  }

  function renderWorkers(force = false) {
    const sig = JSON.stringify({ loaded: app.workersLoaded, error: app.workersError, workers: app.workers });
    if (!force && sig === app.sig.workers) return;
    app.sig.workers = sig;

    const loaded = app.workersLoaded;
    const active = loaded ? app.workers.active : 0;
    const total = loaded ? app.workers.total : 0;
    const text = {
      pill: loaded ? `${active} active / ${total} total` : 'unavailable',
      active: loaded ? String(active) : '—',
      idle: loaded ? String(Math.max(0, total - active)) : '—',
      total: loaded ? String(total) : '—',
    };
    fillWorkerPanel('workers-pill', 'workers-active', 'workers-idle', 'workers-total', 'worker-list', 'worker-empty', text, loaded);
    fillWorkerPanel('diag-workers-pill', 'diag-workers-active', 'diag-workers-idle', 'diag-workers-total', 'diag-worker-list', 'diag-worker-empty', text, loaded);
  }

  /* ---------- Outputs / Packages ---------- */

  function validateOutputs(o) {
    const errors = [];
    const endpoint = typeof o.endpoint === 'string' ? o.endpoint : '';
    if (!(endpoint.startsWith('http://') || endpoint.startsWith('https://'))) {
      errors.push('endpoint must start with lowercase http:// or https://');
    } else {
      const rest = endpoint.slice(endpoint.indexOf('://') + 3);
      const authority = rest.split(/[/?#]/)[0];
      if (!rest || /[\s\u0000-\u001f\u007f]/.test(endpoint) || !authority || authority.startsWith(':')) {
        errors.push('endpoint must contain a host and no whitespace or control characters');
      }
    }
    if (typeof o.bucket !== 'string' || !o.bucket.trim()) errors.push('bucket must not be empty');
    if (typeof o.access_key !== 'string' || !o.access_key.trim()) errors.push('access key must not be empty');
    if (typeof o.secret_key !== 'string' || !o.secret_key.trim()) errors.push('secret key must not be empty');
    if (o.mode !== 'push' && o.mode !== 'deploy') errors.push("mode must be 'push' or 'deploy'");
    return errors;
  }

  function fillOutputsForm(outputs) {
    if (!outputs || typeof outputs !== 'object') return;
    $('output-mode').value = outputs.mode === 'deploy' ? 'deploy' : 'push';
    $('output-bucket').value = typeof outputs.bucket === 'string' ? outputs.bucket : '';
    $('output-endpoint').value = typeof outputs.endpoint === 'string' ? outputs.endpoint : '';
    $('output-access-key').value = typeof outputs.access_key === 'string' ? outputs.access_key : '';
    $('output-secret').value = '';
  }

  function readOutputsForm() {
    return {
      endpoint: $('output-endpoint').value.trim(),
      bucket: $('output-bucket').value.trim(),
      access_key: $('output-access-key').value.trim(),
      secret_key: $('output-secret').value.trim(),
      mode: $('output-mode').value,
    };
  }

  function outputsSecretAvailable() {
    if ($('output-secret').value.trim()) return true;
    if (app.importedSecretPresent) return true;
    return Boolean(app.outputs && typeof app.outputs.secret_key === 'string' && app.outputs.secret_key.trim());
  }

  function validateOutputsForm(showToast) {
    const form = readOutputsForm();
    const errors = validateOutputs({ ...form, secret_key: outputsSecretAvailable() ? 'present' : '' });
    const msg = $('outputs-form-msg');
    if (errors.length === 0) {
      msg.textContent = 'Validation passed — endpoint, bucket, keys and mode satisfy the rules in outputs.rs.';
      msg.className = 'form-msg ok';
      if (showToast) toast('Package validation passed.', 'ok');
      return true;
    }
    msg.textContent = `Validation failed: ${errors.join('; ')}.`;
    msg.className = 'form-msg bad';
    if (showToast) toast('Package validation failed — see the form message.', 'error');
    return false;
  }

  async function saveOutputs() {
    const msg = $('outputs-form-msg');
    const local = readOutputsForm();
    const secret = local.secret_key || (app.outputs && typeof app.outputs.secret_key === 'string' ? app.outputs.secret_key : '');
    const errors = validateOutputs({ ...local, secret_key: secret });
    if (errors.length > 0) {
      msg.textContent = `Validation failed: ${errors.join('; ')}.`;
      msg.className = 'form-msg bad';
      toast('Package validation failed — see the form message.', 'error');
      return;
    }
    const payload = { ...local, secret_key: secret };
    const button = $('outputs-save');
    button.disabled = true;
    const label = button.textContent;
    button.textContent = 'Saving…';
    try {
      const reply = await fetchJson('/api/outputs/config', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (reply && reply.outputs && typeof reply.outputs === 'object') {
        app.outputs = reply.outputs;
        app.outputsLoaded = true;
        app.outputsError = '';
      }
      app.outputsFormDirty = false;
      app.importedSecretPresent = false;
      $('output-secret').value = '';
      msg.textContent = 'Saved — the validated output configuration is stored in the running service.';
      msg.className = 'form-msg ok';
      toast('Output package saved.', 'ok');
      app.sig.outputs = '';
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Save package failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  function previewOutputTarget() {
    const note = $('outputs-preview-note');
    if (!app.outputsLoaded || !app.outputs) {
      const text = 'Output configuration unavailable.';
      if (note) note.textContent = text;
      toast(text, 'error');
      return;
    }
    const o = app.outputs;
    const target = `${display(o.mode)} → ${display(o.bucket)} @ ${display(o.endpoint)}`;
    if (note) note.textContent = `Preview target: ${target} (access key ${display(o.access_key)}, secret hidden).`;
    toast(`Output target: ${target}`, 'info');
  }

  function resetOutputsForm() {
    app.outputsFormDirty = false;
    app.importedSecretPresent = false;
    fillOutputsForm(app.outputs || { mode: 'push', bucket: '', endpoint: '', access_key: '' });
    const msg = $('outputs-form-msg');
    if (app.outputsLoaded && app.outputs) {
      msg.textContent = 'Reset to the configuration last read from GET /api/outputs/config.';
      msg.className = 'form-msg';
    } else {
      msg.textContent = '';
      msg.className = 'form-msg';
    }
  }

  function renderOutputs(force = false) {
    const sig = JSON.stringify({ loaded: app.outputsLoaded, error: app.outputsError, outputs: app.outputs });
    const changed = sig !== app.sig.outputs;
    if (!force && !changed) return;
    app.sig.outputs = sig;

    const kv = $('outputs-kv');
    const note = $('outputs-note');
    const pill = $('outputs-pill');
    const packageList = $('package-list');

    if (!app.outputsLoaded || !app.outputs) {
      pill.textContent = 'unavailable';
      pill.className = 'pill pill-bad';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Output configuration could not be loaded.'));
      note.className = 'status-line bad';
      note.textContent = app.outputsError || 'GET /api/outputs/config did not answer.';
      packageList.replaceChildren(el('li', { class: 'entity-note is-error' }, 'Package unavailable — output configuration could not be loaded.'));
      updateChannelDialogOutputs();
      return;
    }

    const o = app.outputs;
    const errors = validateOutputs(o);
    const mode = typeof o.mode === 'string' ? o.mode : '—';
    const rows = [
      ['Mode', el('span', { class: `badge ${mode === 'deploy' ? 'badge-complete' : 'badge-queued'}`, text: mode })],
      ['Bucket', el('code', { text: display(o.bucket) })],
      ['Endpoint', el('code', { text: display(o.endpoint) })],
      ['Access key', el('code', { text: display(o.access_key) })],
      ['Secret key', typeof o.secret_key === 'string' && o.secret_key
        ? el('span', { class: 'kv-ok', text: 'configured (hidden)' })
        : el('span', { class: 'kv-bad', text: 'missing' })],
    ];
    const frag = [];
    for (const [term, node] of rows) frag.push(el('dt', { text: term }), el('dd', {}, node));
    kv.replaceChildren(...frag);

    packageList.replaceChildren(el('li', { class: 'entity-item' },
      el('span', { class: 'entity-row' },
        el('span', { class: 'entity-name', text: display(o.bucket) }),
        el('span', { class: `badge ${mode === 'deploy' ? 'badge-complete' : 'badge-queued'}`, text: mode })),
      el('span', { class: 'entity-meta' }, el('code', { text: display(o.endpoint) }))));

    if (errors.length === 0) {
      pill.textContent = 'config valid';
      pill.className = 'pill pill-ok';
      note.className = 'status-line ok';
      note.textContent = 'Configuration valid — endpoint, bucket, credentials and mode pass local validation. Validation is pure: no network probe or upload happens in this slice.';
    } else {
      pill.textContent = 'needs attention';
      pill.className = 'pill pill-bad';
      note.className = 'status-line bad';
      note.textContent = `Validation failed: ${errors.join('; ')}.`;
    }

    updateChannelDialogOutputs();
    if (changed && !app.outputsFormDirty) {
      fillOutputsForm(o);
      $('outputs-form-msg').textContent = '';
      $('outputs-form-msg').className = 'form-msg';
    }
  }

  /* ---------- Packages: packages, variants, config editor, preview, materialization ---------- */

  function currentPackage() {
    return app.packages.find((pkg) => pkg && pkg.id === app.selectedPackage) || null;
  }

  function replacePackageLocal(pkg) {
    if (!pkg || !Number.isInteger(pkg.id)) return;
    const index = app.packages.findIndex((item) => item && item.id === pkg.id);
    if (index >= 0) app.packages[index] = pkg;
    else app.packages.push(pkg);
    app.sig.packages = '';
  }

  function packageTypeLabel(type) {
    return {
      hls: 'HLS', dash: 'DASH', rtmp: 'RTMP', mp4: 'MP4', transportstream: 'Transport Stream',
      cmaf: 'CMAF', mp3: 'MP3', youtubelive: 'Live target A', facebooklive: 'Live target B', periscope: 'Live target C', rtmpazure: 'RTMP (Azure)',
    }[type] || String(type || '—');
  }

  function channelNameFor(id) {
    if (!Number.isInteger(id)) return 'None';
    const channel = app.channels.find((item) => item && item.id === id);
    return channel ? `#${id} · ${String(channel.name ?? '')}` : `#${id}`;
  }

  function selectPackage(id) {
    if (!Number.isInteger(id) || app.selectedPackage === id) return;
    app.selectedPackage = id;
    app.packageConfigDirty = false;
    app.sig.packages = '';
    renderPackages(true);
  }

  async function fetchMaterializeStatus(id, options = {}) {
    if (!Number.isInteger(id)) return;
    if (app.materialize.id === id && app.materialize.loading) return;
    app.materialize = { id, data: app.materialize.id === id ? app.materialize.data : null, error: '', loading: true };
    try {
      const data = await fetchJson(`/api/packages/${id}/materialization`);
      if (app.materialize.id !== id) return;
      app.materialize = { id, data, error: '', loading: false };
      const msg = $('package-materialize-msg');
      if (msg && !options.silent) { msg.textContent = ''; msg.className = 'form-msg'; }
    } catch (err) {
      if (app.materialize.id !== id) return;
      app.materialize = { id, data: null, error: err.message, loading: false };
      if (!options.silent) toast(`Materialization status failed — ${err.message}`, 'error');
    }
    app.sig.packages = '';
    renderPackages(true);
  }

  function renderPackages(force = false) {
    if (app.packagesLoaded) {
      if (app.packages.length === 0) app.selectedPackage = null;
      else if (app.selectedPackage === null || !app.packages.some((pkg) => pkg && pkg.id === app.selectedPackage)) {
        app.selectedPackage = app.packages[0].id;
        app.packageConfigDirty = false;
      }
    }
    const sig = JSON.stringify({
      loaded: app.packagesLoaded,
      error: app.packagesError,
      packages: app.packages,
      selected: app.selectedPackage,
      materialize: app.materialize,
      channels: app.channels,
      configDirty: app.packageConfigDirty,
    });
    if (!force && sig === app.sig.packages) return;
    app.sig.packages = sig;

    const pill = $('packages-pill');
    if (pill) pill.textContent = app.packagesLoaded ? `Live · ${app.packages.length} package${app.packages.length === 1 ? '' : 's'}` : 'unavailable';

    const list = $('package-list');
    const empty = $('package-list-empty');
    if (!app.packagesLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Packages unavailable — ${app.packagesError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.packages.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.packages.map((pkg) => {
        const selected = pkg.id === app.selectedPackage;
        const variants = Array.isArray(pkg.variants) ? pkg.variants : [];
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${selected ? ' is-selected' : ''}`,
            'data-package-id': String(pkg.id),
            'aria-pressed': selected ? 'true' : 'false',
            title: `View package #${pkg.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${pkg.id}` }),
              el('span', { class: 'entity-name', text: String(pkg.name ?? '') }),
              el('span', { class: 'pill pill-quiet', text: packageTypeLabel(pkg.package_type) })),
            el('span', { class: 'entity-sub', text: `${variants.length} variant${variants.length === 1 ? '' : 's'} · channel ${pkg.channel_id ? `#${pkg.channel_id}` : 'none'}` })));
      }));
    }

    const pkg = currentPackage();
    $('variant-add-button').disabled = !pkg;
    $('variant-panel-title').textContent = pkg ? `Variants · ${String(pkg.name ?? '')}` : 'Selected package';
    renderVariantList(pkg);
    renderPackageDetail(pkg);
    if (pkg && app.materialize.id !== pkg.id && !app.materialize.loading) {
      fetchMaterializeStatus(pkg.id, { silent: true });
    }
    translateScreen('packages');
  }

  function renderVariantList(pkg) {
    const list = $('variant-list');
    const empty = $('variant-list-empty');
    const variants = pkg && Array.isArray(pkg.variants) ? pkg.variants : [];
    if (!pkg) {
      list.replaceChildren();
      empty.hidden = true;
      return;
    }
    if (!variants.length) {
      list.replaceChildren();
      empty.hidden = false;
      return;
    }
    empty.hidden = true;
    list.replaceChildren(...variants.map((variant) => el('li', {},
      el('div', { class: 'entity-item variant-item' },
        el('span', { class: 'entity-row' },
          el('span', { class: 'entity-name', text: String(variant.name ?? '') }),
          el('span', { class: 'entity-meta', text: variant.rendition ? `rendition ${variant.rendition}` : 'any rendition' })),
        el('span', { class: 'entity-sub', text: `video ${variant.video_stream || '—'} · audio ${variant.audio_stream || '—'} · config ${Object.keys(variant.config && typeof variant.config === 'object' ? variant.config : {}).length} key(s)` }),
        el('div', { class: 'toolbar-actions' },
          el('button', { class: 'btn btn-sm', type: 'button', title: 'Duplicate this variant.', onclick: () => duplicateVariant(pkg, variant) }, 'Duplicate'),
          el('button', { class: 'btn btn-sm', type: 'button', title: 'Edit this variant.', onclick: () => openVariantDialog(pkg, variant) }, 'Edit'),
          el('button', { class: 'btn btn-sm btn-danger', type: 'button', title: 'Remove this variant.', onclick: () => removeVariant(pkg, variant) }, 'Remove'))))));
  }

  function renderPackageDetail(pkg) {
    const pill = $('package-detail-pill');
    const kv = $('package-detail-kv');
    const controls = ['package-edit-button', 'package-copy-button', 'package-remove-button', 'package-preview-button', 'package-materialize-button', 'package-materialize-refresh', 'package-config-save', 'package-config-reset'];
    for (const id of controls) $(id).disabled = !pkg;
    const textarea = $('package-config-json');
    if (!pkg) {
      pill.textContent = app.packagesLoaded ? 'no package' : 'unavailable';
      pill.className = 'pill pill-quiet';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, app.packagesLoaded ? 'No package selected. Use + to add an output package.' : (app.packagesError || 'Packages unavailable.')));
      textarea.value = '';
      textarea.disabled = true;
      $('package-materialize-pill').textContent = 'unknown';
      $('package-materialize-pill').className = 'pill pill-quiet';
      $('package-materialize-kv').replaceChildren(el('dd', { class: 'kv-empty' }, 'Select a package to inspect materialization status.'));
      $('package-materialize-files').replaceChildren();
      return;
    }
    textarea.disabled = false;
    pill.textContent = packageTypeLabel(pkg.package_type);
    pill.className = 'pill pill-ok';
    const variants = Array.isArray(pkg.variants) ? pkg.variants : [];
    const rows = [
      ['Name', String(pkg.name ?? '')],
      ['Package type', `${packageTypeLabel(pkg.package_type)} (${String(pkg.package_type)})`],
      ['Channel', channelNameFor(pkg.channel_id)],
      ['Variants', String(variants.length)],
      ['Config', JSON.stringify(pkg.config && typeof pkg.config === 'object' ? pkg.config : {})],
    ];
    const frag = [];
    for (const [term, value] of rows) frag.push(el('dt', { text: term }), el('dd', {}, term === 'Config' ? el('code', { text: value }) : el('span', { text: value })));
    kv.replaceChildren(...frag);

    if (!app.packageConfigDirty) textarea.value = JSON.stringify(pkg.config && typeof pkg.config === 'object' ? pkg.config : {}, null, 2);

    const status = app.materialize.id === pkg.id ? app.materialize : { id: pkg.id, data: null, error: '', loading: false };
    const mPill = $('package-materialize-pill');
    const mKv = $('package-materialize-kv');
    const mFiles = $('package-materialize-files');
    if (status.loading && !status.data) {
      mPill.textContent = 'loading…';
      mPill.className = 'pill';
      mKv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Reading GET /api/packages/{id}/materialize…'));
      mFiles.replaceChildren();
    } else if (status.error && !status.data) {
      mPill.textContent = 'status error';
      mPill.className = 'pill pill-bad';
      mKv.replaceChildren(el('dd', { class: 'kv-empty' }, status.error));
      mFiles.replaceChildren();
    } else if (status.data) {
      const data = status.data;
      mPill.textContent = data.materialized ? 'materialized' : 'not materialized';
      mPill.className = `pill ${data.materialized ? 'pill-ok' : 'pill-quiet'}`;
      const variants = Array.isArray(data.variants) ? data.variants : [];
      const variantsReady = variants.filter((variant) => variant && variant.materialized).length;
      mKv.replaceChildren(
        el('dt', { text: 'Directory' }), el('dd', {}, el('code', { text: String(data.directory || '—') })),
        el('dt', { text: 'Manifest' }), el('dd', {}, el('code', { text: String(data.manifest || '—') })),
        el('dt', { text: 'Stream URL' }), el('dd', {}, el('code', { text: String(data.stream_url || 'not materialized yet') })),
        el('dt', { text: 'Preview page' }), el('dd', {}, el('code', { text: String(data.preview_page || '—') })),
        el('dt', { text: 'Master playlist' }), el('dd', {}, el('code', { text: String(data.master_url || '—') })),
        el('dt', { text: 'Variants materialized' }), el('dd', {}, el('span', { text: `${variantsReady}/${variants.length}` })));
      const files = Array.isArray(data.files) ? data.files : [];
      mFiles.replaceChildren(...files.map((file) => el('li', {},
        el('span', { text: String(file.name ?? '') }),
        el('span', { class: 'entity-meta', text: `${Number(file.size) || 0} bytes` }))));
      if (!files.length) mFiles.replaceChildren(el('li', { class: 'kv-muted', text: 'No files written yet. Press Materialize to create the package outputs.' }));
    } else {
      mPill.textContent = 'unknown';
      mPill.className = 'pill pill-quiet';
      mKv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Status not loaded yet.'));
      mFiles.replaceChildren();
    }
  }

  function openPackageDialog(pkg) {
    const editing = Boolean(pkg);
    app.editingPackage = editing ? pkg.id : null;
    $('dialog-package-title').textContent = editing ? 'Edit Package' : 'Configure Package';
    $('package-name').value = editing ? String(pkg.name ?? '') : '';
    const typeSelect = $('package-type');
    const known = Array.from(typeSelect.options).map((option) => option.value);
    if (editing && pkg.package_type && !known.includes(pkg.package_type)) {
      typeSelect.append(el('option', { value: String(pkg.package_type) }, packageTypeLabel(pkg.package_type)));
    }
    typeSelect.value = editing && pkg.package_type ? String(pkg.package_type) : 'hls';
    const channelSelect = $('package-channel');
    channelSelect.replaceChildren(el('option', { value: '' }, 'None'), ...app.channels.map((channel) => el('option', { value: String(channel.id) }, `#${channel.id} · ${String(channel.name ?? '')}`)));
    channelSelect.value = editing && Number.isInteger(pkg.channel_id) && app.channels.some((channel) => channel.id === pkg.channel_id) ? String(pkg.channel_id) : '';
    $('package-edit-config').value = editing ? JSON.stringify(pkg.config && typeof pkg.config === 'object' ? pkg.config : {}, null, 2) : '{}';
    $('package-msg').textContent = '';
    $('package-msg').className = 'form-msg bad';
    openDialog('dialog-package');
    translateTree($('dialog-package'));
    $('package-name').focus();
  }

  async function handlePackageSubmit(event) {
    event.preventDefault();
    const msg = $('package-msg');
    msg.textContent = '';
    const name = $('package-name').value.trim();
    if (!name) { msg.textContent = 'Package name is required.'; $('package-name').focus(); return; }
    let config;
    try {
      config = JSON.parse($('package-edit-config').value.trim() || '{}');
    } catch (err) {
      msg.textContent = `Config is not valid JSON: ${err.message}`;
      return;
    }
    if (!config || typeof config !== 'object' || Array.isArray(config)) {
      msg.textContent = 'Config must be a JSON object.';
      return;
    }
    const channelValue = $('package-channel').value;
    const payload = {
      name,
      package_type: $('package-type').value,
      channel_id: channelValue ? Number(channelValue) : null,
      config,
    };
    const editing = Number.isInteger(app.editingPackage);
    const save = $('package-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/packages/${app.editingPackage}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload) })
        : await fetchJson('/api/packages', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload) });
      const saved = reply && reply.package ? reply.package : null;
      const id = saved ? saved.id : (reply && reply.id);
      if (saved) replacePackageLocal(saved);
      if (Number.isInteger(id)) { app.selectedPackage = id; app.packageConfigDirty = false; }
      closeDialog('dialog-package');
      toast(editing ? `Package #${id} updated.` : `Package #${id} added.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Package save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function copySelectedPackage() {
    const pkg = currentPackage();
    if (!pkg) return;
    try {
      const reply = await fetchJson(`/api/packages/${pkg.id}/copy`, { method: 'POST' });
      if (reply && reply.package) replacePackageLocal(reply.package);
      if (reply && Number.isInteger(reply.id)) { app.selectedPackage = reply.id; app.packageConfigDirty = false; }
      toast(`Package #${pkg.id} copied to #${reply && reply.id}.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      toast(`Copy package failed — ${err.message}`, 'error');
    }
  }

  async function removeSelectedPackage() {
    const pkg = currentPackage();
    if (!pkg) return;
    try {
      await fetchJson(`/api/packages/${pkg.id}`, { method: 'DELETE' });
      app.packages = app.packages.filter((item) => item && item.id !== pkg.id);
      app.selectedPackage = null;
      app.packageConfigDirty = false;
      app.sig.packages = '';
      toast(`Package #${pkg.id} removed.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      toast(`Remove package failed — ${err.message}`, 'error');
    }
  }

  function openVariantDialog(pkg, variant) {
    if (!pkg) { toast('Select a package first.', 'error'); return; }
    const editing = Boolean(variant);
    app.editingVariant = { packageId: pkg.id, variantId: editing ? variant.id : null };
    $('dialog-variant-title').textContent = editing ? 'Edit Variant' : 'Configure Variant';
    $('variant-name').value = editing ? String(variant.name ?? '') : '';
    $('variant-rendition').value = editing ? String(variant.rendition ?? '') : '';
    $('variant-video-stream').value = editing ? String(variant.video_stream ?? '') : '';
    $('variant-audio-stream').value = editing ? String(variant.audio_stream ?? '') : '';
    $('variant-config').value = editing ? JSON.stringify(variant.config && typeof variant.config === 'object' ? variant.config : {}, null, 2) : '{}';
    const renditions = new Set();
    for (const program of app.programs) {
      if (!program || !Array.isArray(program.renditions)) continue;
      program.renditions.forEach((rendition, index) => renditions.add(renditionLabel(rendition, index)));
    }
    $('variant-rendition-options').replaceChildren(...Array.from(renditions).map((name) => el('option', { value: name }, name)));
    $('variant-msg').textContent = '';
    $('variant-msg').className = 'form-msg bad';
    openDialog('dialog-variant');
    translateTree($('dialog-variant'));
    $('variant-name').focus();
  }

  async function handleVariantSubmit(event) {
    event.preventDefault();
    const msg = $('variant-msg');
    msg.textContent = '';
    const state = app.editingVariant;
    if (!state) return;
    const name = $('variant-name').value.trim();
    if (!name) { msg.textContent = 'Variant name is required.'; $('variant-name').focus(); return; }
    let config;
    try {
      config = JSON.parse($('variant-config').value.trim() || '{}');
    } catch (err) {
      msg.textContent = `Variant config is not valid JSON: ${err.message}`;
      return;
    }
    if (!config || typeof config !== 'object' || Array.isArray(config)) {
      msg.textContent = 'Variant config must be a JSON object.';
      return;
    }
    const payload = {
      name,
      rendition: $('variant-rendition').value.trim(),
      video_stream: $('variant-video-stream').value.trim(),
      audio_stream: $('variant-audio-stream').value.trim(),
      config,
    };
    const editing = Number.isInteger(state.variantId);
    const save = $('variant-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/packages/${state.packageId}/variants/${state.variantId}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload) })
        : await fetchJson(`/api/packages/${state.packageId}/variants`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload) });
      if (reply && reply.package) replacePackageLocal(reply.package);
      closeDialog('dialog-variant');
      toast(editing ? `Variant ${name} updated.` : `Variant ${name} added.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Variant save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function duplicateVariant(pkg, variant) {
    try {
      const reply = await fetchJson(`/api/packages/${pkg.id}/variants/${variant.id}/copy`, { method: 'POST' });
      if (reply && reply.package) replacePackageLocal(reply.package);
      toast(`Variant ${variant.name} duplicated.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      toast(`Duplicate variant failed — ${err.message}`, 'error');
    }
  }

  async function removeVariant(pkg, variant) {
    try {
      const reply = await fetchJson(`/api/packages/${pkg.id}/variants/${variant.id}`, { method: 'DELETE' });
      if (reply && reply.package) replacePackageLocal(reply.package);
      toast(`Variant ${variant.name} removed.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      toast(`Remove variant failed — ${err.message}`, 'error');
    }
  }

  async function savePackageConfig() {
    const pkg = currentPackage();
    const msg = $('package-config-msg');
    if (!pkg) return;
    msg.textContent = '';
    msg.className = 'form-msg';
    let config;
    try {
      config = JSON.parse($('package-config-json').value.trim() || '{}');
    } catch (err) {
      msg.textContent = `Config is not valid JSON: ${err.message}`;
      msg.className = 'form-msg bad';
      return;
    }
    if (!config || typeof config !== 'object' || Array.isArray(config)) {
      msg.textContent = 'Config must be a JSON object.';
      msg.className = 'form-msg bad';
      return;
    }
    const button = $('package-config-save');
    button.disabled = true;
    try {
      const reply = await fetchJson(`/api/packages/${pkg.id}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ config }) });
      if (reply && reply.package) replacePackageLocal(reply.package);
      app.packageConfigDirty = false;
      msg.textContent = 'Package configuration saved through PUT /api/packages/{id}.';
      msg.className = 'form-msg ok';
      toast(`Package #${pkg.id} configuration saved.`, 'ok');
      renderPackages(true);
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Package config save failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
    }
  }

  function resetPackageConfigForm() {
    const pkg = currentPackage();
    app.packageConfigDirty = false;
    $('package-config-json').value = pkg ? JSON.stringify(pkg.config && typeof pkg.config === 'object' ? pkg.config : {}, null, 2) : '';
    $('package-config-msg').textContent = '';
    $('package-config-msg').className = 'form-msg';
  }

  async function materializePackageById(id, options = {}) {
    if (!Number.isInteger(id)) return null;
    const msg = $('package-materialize-msg');
    const button = $('package-materialize-button');
    if (msg) { msg.textContent = 'Materializing…'; msg.className = 'form-msg'; }
    if (button) button.disabled = true;
    try {
      const reply = await fetchJson(`/api/packages/${id}/materialize`, { method: 'POST' });
      if (reply && reply.package) replacePackageLocal(reply.package);
      const files = Array.isArray(reply && reply.files) ? reply.files : [];
      if (msg) {
        msg.textContent = `Materialized package #${id} — ${files.length} file${files.length === 1 ? '' : 's'} written.`;
        msg.className = 'form-msg ok';
      }
      if (!options.silent) toast(`Package #${id} materialized (${files.length} file${files.length === 1 ? '' : 's'}).`, 'ok');
      await fetchMaterializeStatus(id, { silent: true });
      if (app.packagePreview.packageId === id) await loadPackagePreview(id, app.packagePreview.variantId);
      await refreshAll();
      return reply;
    } catch (err) {
      if (msg) { msg.textContent = `Materialize failed: ${err.message}`; msg.className = 'form-msg bad'; }
      if (!options.silent) toast(`Materialize failed — ${err.message}`, 'error');
      return null;
    } finally {
      if (button) button.disabled = !currentPackage();
    }
  }

  /* ---------- Live publish jobs: /api/live/publish ---------- */

  function applyLivePublishPayload(payload) {
    const state = app.livePublish;
    state.jobs = payload && Array.isArray(payload.jobs) ? payload.jobs : [];
    state.loaded = true;
    state.error = '';
    state.maxRunning = payload && payload.max_running != null ? payload.max_running : state.maxRunning;
    if (payload && Array.isArray(payload.protocols) && payload.protocols.length) state.protocols = payload.protocols;
    if (state.selectedId != null && !state.jobs.some((job) => job && job.id === state.selectedId)) state.selectedId = null;
  }

  function renderLivePublish() {
    const list = $('live-publish-jobs');
    const state = app.livePublish;
    const jobs = Array.isArray(state.jobs) ? state.jobs : [];
    const running = jobs.filter((job) => job && job.status === 'running').length;
    const pill = $('live-publish-pill');
    if (pill) {
      if (state.error && !state.loaded) {
        pill.textContent = 'unavailable';
        pill.className = 'pill pill-bad';
      } else if (!state.loaded) {
        pill.textContent = 'loading…';
        pill.className = 'pill';
      } else {
        pill.textContent = `Live · ${running} running / ${jobs.length} job${jobs.length === 1 ? '' : 's'}${state.maxRunning != null ? ` (max ${state.maxRunning})` : ''}`;
        pill.className = `pill ${running ? 'pill-ok' : 'pill-quiet'}`;
      }
    }
    if (list) {
      if (!jobs.length) {
        list.replaceChildren(el('li', { class: 'kv-muted', text: state.loaded ? 'No live publish jobs yet.' : (state.error || 'Live publish status unavailable.') }));
      } else {
        list.replaceChildren(...jobs.map((job) => {
          const selected = job.id === state.selectedId;
          const statusPill = job.status === 'running' ? 'pill-ok' : (job.status === 'failed' || job.status === 'timed_out' ? 'pill-bad' : 'pill-quiet');
          return el('li', {},
            el('button', {
              type: 'button',
              class: `entity-item${selected ? ' is-selected' : ''}`,
              'data-live-job-id': String(job.id),
              'aria-pressed': selected ? 'true' : 'false',
              title: `Select publish job #${job.id}`,
            },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${job.id}` }),
              el('span', { class: 'entity-name', text: `${job.protocol} → ${job.target}` }),
              el('span', { class: `pill ${statusPill}`, text: String(job.status ?? '') })),
            el('span', { class: 'entity-sub', text: `pid ${job.pid ?? '—'} · exit ${job.exit_code ?? '—'} · ${job.elapsed_ms ?? 0} ms · ${job.encoder || '—'}${job.hardware ? ' (hardware)' : ''}` })));
        }));
      }
    }
    const job = jobs.find((item) => item && item.id === state.selectedId);
    const detail = $('live-publish-detail');
    if (detail) {
      if (!job) {
        detail.textContent = state.error && !state.loaded ? `Live publish unavailable — ${state.error}` : 'No publish job selected.';
      } else {
        detail.textContent = `Job #${job.id} · ${job.protocol}/${job.muxer} → ${job.target} · status ${job.status} · pid ${job.pid ?? '—'} · exit ${job.exit_code ?? '—'} · ${job.elapsed_ms ?? 0} ms · encoder ${job.encoder || '—'}${job.hardware ? ' (hardware)' : ''}${job.name ? ` · ${job.name}` : ''}`;
      }
    }
    const stderr = $('live-publish-stderr');
    if (stderr) stderr.textContent = job ? String(job.stderr || '') : '';
    for (const id of ['live-publish-stop', 'live-publish-cancel']) {
      const button = $(id);
      if (button) button.disabled = !job;
    }
  }

  async function refreshLivePublish(options = {}) {
    try {
      const payload = await fetchJson('/api/live/publish');
      applyLivePublishPayload(payload);
      renderLivePublish();
      if (!options.silent) toast('Live publish jobs refreshed.', 'ok');
    } catch (err) {
      app.livePublish.loaded = false;
      app.livePublish.error = err.message;
      renderLivePublish();
      if (!options.silent) toast(`Live publish refresh failed — ${err.message}`, 'error');
    }
  }

  async function handleLivePublishSubmit(event) {
    event.preventDefault();
    const msg = $('live-publish-msg');
    if (msg) { msg.textContent = ''; msg.className = 'form-msg'; }
    const target = $('live-publish-target').value.trim();
    const sourceFile = $('live-publish-source-file').value.trim();
    const sourceUrl = $('live-publish-source-url').value.trim();
    const timeoutText = $('live-publish-timeout').value.trim();
    const packageText = $('live-publish-package-id').value.trim();
    if (!target) {
      if (msg) { msg.textContent = 'Target URL is required.'; msg.className = 'form-msg bad'; }
      return;
    }
    if (!sourceFile && !sourceUrl) {
      if (msg) { msg.textContent = 'Provide either a source file or a source URL.'; msg.className = 'form-msg bad'; }
      return;
    }
    const payload = {
      protocol: $('live-publish-protocol').value,
      target,
      timeout_secs: timeoutText ? Number(timeoutText) : 3600,
    };
    if (sourceFile) payload.source_file = sourceFile;
    if (sourceUrl) payload.source_url = sourceUrl;
    if (packageText) payload.package_id = Number(packageText);
    const button = $('live-publish-start');
    if (button) button.disabled = true;
    try {
      const reply = await fetchJson('/api/live/publish', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (reply && reply.job) {
        app.livePublish.selectedId = reply.job.id;
        app.livePublish.jobs = [...app.livePublish.jobs.filter((job) => job && job.id !== reply.job.id), reply.job];
        app.livePublish.loaded = true;
        app.livePublish.error = '';
        if (msg) {
          msg.textContent = `Started live publish job #${reply.job.id} (pid ${reply.job.pid}).`;
          msg.className = 'form-msg ok';
        }
        toast(`Live publish job #${reply.job.id} started.`, 'ok');
      }
      renderLivePublish();
      await refreshLivePublish({ silent: true });
    } catch (err) {
      if (msg) { msg.textContent = `Start failed: ${err.message}`; msg.className = 'form-msg bad'; }
      toast(`Live publish start failed — ${err.message}`, 'error');
    } finally {
      if (button) button.disabled = false;
    }
  }

  async function controlLivePublish(action) {
    const id = app.livePublish.selectedId;
    const msg = $('live-publish-msg');
    if (!Number.isInteger(id)) {
      if (msg) { msg.textContent = 'Select a publish job first.'; msg.className = 'form-msg bad'; }
      return;
    }
    try {
      const reply = await fetchJson(`/api/live/publish/${id}/${action}`, { method: 'POST' });
      const job = reply && reply.job ? reply.job : null;
      if (job) app.livePublish.jobs = app.livePublish.jobs.map((item) => (item && item.id === job.id ? job : item));
      if (msg) {
        msg.textContent = `${action === 'stop' ? 'Stop' : 'Cancel'} requested for job #${id} (${job ? job.status : 'ok'}).`;
        msg.className = 'form-msg ok';
      }
      renderLivePublish();
      await refreshLivePublish({ silent: true });
    } catch (err) {
      if (msg) { msg.textContent = `${action === 'stop' ? 'Stop' : 'Cancel'} failed: ${err.message}`; msg.className = 'form-msg bad'; }
      toast(`Live publish ${action} failed — ${err.message}`, 'error');
    }
  }

  function packagePreviewUrl(pkg, data, variantId) {
    if (!pkg || !data) return '';
    const origin = location.origin || '';
    let path = '';
    if (variantId) {
      const variant = Array.isArray(data.variants)
        ? data.variants.find((item) => String(item.id) === String(variantId))
        : null;
      if (variant && (variant.preview_page || variant.stream_url)) {
        path = String(variant.preview_page || variant.stream_url);
      }
    } else if (data.master_preview || data.master_url) {
      path = String(data.master_preview || data.master_url);
    } else if (data.preview_page || data.stream_url) {
      path = String(data.preview_page || data.stream_url);
    }
    return path ? `${origin}${path}` : '';
  }

  function drawQrPlaceholder(canvas) {
    if (!canvas) return;
    const ctx = canvas.getContext && canvas.getContext('2d');
    if (!ctx) return;
    const size = canvas.width;
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, size, size);
    ctx.fillStyle = '#d7dee8';
    const start = Math.floor(size * 0.22);
    const cell = Math.max(4, Math.floor((size * 0.56) / 9));
    for (let y = 0; y < 9; y += 1) {
      for (let x = 0; x < 9; x += 1) {
        if ((x + y) % 2 === 0) ctx.fillRect(start + x * cell, start + y * cell, cell, cell);
      }
    }
  }

  function drawQrModules(canvas, modules) {
    if (!canvas) return;
    const ctx = canvas.getContext && canvas.getContext('2d');
    if (!ctx) return;
    const rows = Array.isArray(modules) ? modules : [];
    const dim = rows.length;
    const size = canvas.width;
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, size, size);
    if (!dim) {
      drawQrPlaceholder(canvas);
      return;
    }
    const quiet = 4;
    const totalModules = dim + quiet * 2;
    const cell = Math.max(1, Math.floor(size / totalModules));
    const offset = Math.floor((size - cell * totalModules) / 2);
    ctx.fillStyle = '#0b111a';
    for (let y = 0; y < dim; y += 1) {
      const row = String(rows[y] || '');
      for (let x = 0; x < dim; x += 1) {
        if (row.charAt(x) === '1') {
          ctx.fillRect(offset + (x + quiet) * cell, offset + (y + quiet) * cell, cell, cell);
        }
      }
    }
  }

  async function renderPackageQr(url) {
    const canvas = $('package-preview-code');
    const note = $('package-preview-code-note');
    const eccSelect = $('package-preview-ecc');
    const ecc = eccSelect && ['L', 'M', 'Q', 'H'].includes(eccSelect.value) ? eccSelect.value : 'L';
    const token = (app.packageQrToken || 0) + 1;
    app.packageQrToken = token;
    const text = String(url || '');
    if (!text) {
      drawQrModules(canvas, []);
      if (note) {
        note.textContent = 'QR code appears once the package or variant is materialized and a URL exists.';
        translateTree(note);
      }
      return;
    }
    try {
      const reply = await fetchJson('/api/qr', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ text, ecc }),
      });
      if (app.packageQrToken !== token) return;
      drawQrModules(canvas, reply && reply.modules);
      if (note) {
        const modeLabel = reply.mode === 'numeric' ? 'numeric optimized mode' : (reply.mode === 'alphanumeric' ? 'alphanumeric optimized mode' : 'byte mode');
        note.textContent = `Standards-compliant QR code (version ${reply.version}, ECC ${reply.ecc}, ${reply.size}×${reply.size} modules, mask ${reply.mask}, ${modeLabel}, ${reply.utf8_eci ? 'UTF-8 ECI 26' : (reply.mode === 'byte' ? 'ISO-8859-1' : 'no ECI')}) generated by POST /api/qr for this URL. Numeric and alphanumeric payloads use the compact standard modes. Scan it with any QR reader or use Copy URL.`;
        translateTree(note);
      }
    } catch (err) {
      if (app.packageQrToken !== token) return;
      drawQrModules(canvas, []);
      if (note) {
        note.textContent = `QR code unavailable: ${err.message}`;
        translateTree(note);
      }
    }
  }

  function renderPackagePreview() {
    const state = app.packagePreview;
    const pkg = app.packages.find((item) => item && item.id === state.packageId) || null;
    const data = state.data;
    const meta = $('package-preview-meta');
    const select = $('package-preview-variant');
    const urlInput = $('package-preview-url');
    const openLink = $('package-preview-open');
    const materializedPill = $('package-preview-materialized');
    const filesList = $('package-preview-files');
    const video = $('package-preview-video');
    const msg = $('package-preview-msg');
    const help = $('package-preview-help');
    if (!pkg) {
      meta.textContent = 'Select a package to preview its URL and materialization status.';
      select.replaceChildren(el('option', { value: '' }, 'No package'));
      urlInput.value = '';
      openLink.hidden = true;
      openLink.removeAttribute('href');
      materializedPill.textContent = 'unknown';
      materializedPill.className = 'pill pill-quiet';
      filesList.replaceChildren();
      video.hidden = true;
      video.removeAttribute('src');
      renderPackageQr('');
      return;
    }
    if (!data) {
      meta.textContent = `Package #${pkg.id} · ${String(pkg.name ?? '')} · loading preview…`;
      return;
    }
    const variants = Array.isArray(pkg.variants) ? pkg.variants : [];
    const currentVariant = state.variantId || '';
    const variantSignature = variants.map((variant) => `${variant.id}:${variant.name}:${variant.rendition || ''}`).join('|');
    if (select.dataset.packageId !== String(pkg.id) || select.dataset.signature !== variantSignature) {
      select.replaceChildren(el('option', { value: '' }, 'All variants (default)'), ...variants.map((variant) => el('option', { value: String(variant.id) }, `${variant.name}${variant.rendition ? ` · ${variant.rendition}` : ''}`)));
      select.dataset.packageId = String(pkg.id);
      select.dataset.signature = variantSignature;
      translateTree(select);
    }
    if (currentVariant && variants.some((variant) => String(variant.id) === currentVariant)) select.value = currentVariant;
    else select.value = '';
    const variant = variants.find((item) => String(item.id) === select.value) || null;
    const variantInfo = variant && Array.isArray(data.variants)
      ? data.variants.find((item) => item.id === variant.id) || null
      : null;
    const url = packagePreviewUrl(pkg, data, variant ? String(variant.id) : '');
    const isPreviewPage = url.includes('/preview/');
    meta.textContent = `Package #${pkg.id} · ${String(pkg.name ?? '')} · ${packageTypeLabel(pkg.package_type)}${variant ? ` · variant ${variant.name}` : ' · all variants (default)'}`;
    urlInput.value = url;
    if (url) {
      openLink.href = url;
      openLink.textContent = isPreviewPage ? 'Open Preview Page' : 'Open Artifact';
      openLink.hidden = false;
    } else {
      openLink.hidden = true;
      openLink.removeAttribute('href');
    }
    const materialized = variant ? Boolean(variantInfo && variantInfo.materialized) : Boolean(data.materialized);
    materializedPill.textContent = materialized ? 'materialized' : (variant ? 'variant not materialized' : 'not materialized');
    materializedPill.className = `pill ${materialized ? 'pill-ok' : 'pill-quiet'}`;
    const files = variant
      ? (variantInfo && Array.isArray(variantInfo.files) ? variantInfo.files : [])
      : (Array.isArray(data.files) ? data.files : []);
    filesList.classList.add('file-list');
    filesList.replaceChildren(...files.map((file) => el('li', {},
      el('code', { text: String(file.name ?? '') }),
      el('span', { class: 'entity-meta', text: `${Number(file.size) || 0} bytes` }))));
    if (!files.length) {
      filesList.replaceChildren(el('li', { class: 'kv-muted', text: variant ? 'No files for this variant yet — press Materialize Package.' : 'No files on disk yet — press Materialize Package.' }));
    }
    const canPlayMp4 = Boolean(url && /\.mp4(\?|$)/.test(url));
    video.hidden = !canPlayMp4;
    if (canPlayMp4) video.src = url;
    else video.removeAttribute('src');
    if (materialized) {
      if (variant) {
        help.textContent = variantInfo && variantInfo.preview_page
          ? `Variant playlist: ${variantInfo.preview_page} (same-origin; per-variant files below variants/${variant.id}/).`
          : `Variant artifact URL points at the materialized variant output (same-origin).`;
      } else if (data.master_preview) {
        help.textContent = `Master playlist: ${data.master_preview} (same-origin; references each per-variant playlist).`;
      } else if (data.preview_page) {
        help.textContent = `HLS/DASH preview page: ${data.preview_page} (same-origin, no external player library).`;
      } else {
        help.textContent = 'Artifact URL points at the materialized output file (same-origin).';
      }
    } else {
      help.textContent = variant
        ? `Variant ${variant.name} has not been materialized yet. Press Materialize Package to write top-level, per-variant and master outputs.`
        : 'This package has not been materialized yet. Press Materialize Package to write the output files, then copy or open the preview URL.';
    }
    if (msg && !msg.textContent) { msg.textContent = ''; msg.className = 'form-msg'; }
    renderPackageQr(urlInput.value);
    if (currentLang() !== 'en') translateTree($('dialog-package-preview'));
  }

  async function loadPackagePreview(id, variantId) {
    const state = { packageId: id, data: null, variantId: variantId || '' };
    app.packagePreview = state;
    const msg = $('package-preview-msg');
    msg.textContent = '';
    msg.className = 'form-msg';
    try {
      const data = await fetchJson(`/api/packages/${id}/preview`);
      if (app.packagePreview.packageId !== id) return;
      app.packagePreview = { packageId: id, data, variantId: variantId || '' };
      renderPackagePreview();
    } catch (err) {
      msg.textContent = `Preview failed: ${err.message}`;
      msg.className = 'form-msg bad';
      renderPackagePreview();
    }
  }

  async function openPackagePreview(pkg) {
    closeMenus();
    const target = pkg || currentPackage();
    if (!target) { toast('Select a package first.', 'error'); return; }
    app.packagePreview = { packageId: target.id, data: null, variantId: '' };
    $('package-preview-variant').replaceChildren(el('option', { value: '' }, 'All variants (default)'));
    delete $('package-preview-variant').dataset.packageId;
    delete $('package-preview-variant').dataset.signature;
    $('package-preview-msg').textContent = '';
    $('package-preview-msg').className = 'form-msg';
    openDialog('dialog-package-preview');
    translateTree($('dialog-package-preview'));
    await loadPackagePreview(target.id, '');
  }

  async function copyTextToClipboard(text, okMessage) {
    if (!text) { toast('Nothing to copy.', 'error'); return; }
    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        await navigator.clipboard.writeText(text);
      } else {
        const helper = el('textarea', { value: text, 'aria-hidden': 'true' });
        helper.style.position = 'fixed';
        helper.style.opacity = '0';
        document.body.append(helper);
        helper.select();
        const ok = document.execCommand && document.execCommand('copy');
        helper.remove();
        if (!ok) throw new Error('clipboard unavailable');
      }
      toast(okMessage || 'Copied to clipboard.', 'ok');
    } catch (err) {
      toast(`Copy failed — select the URL and copy it manually (${err.message}).`, 'error');
    }
  }

  /* ---------- SNMP (two live panels: SNMP screen + Settings Advanced tab) ---------- */

  function fillSnmpPanel(pillId, kvId, noteId) {
    const kv = $(kvId);
    const note = $(noteId);
    const pill = $(pillId);

    if (app.snmpState === 'loading') {
      pill.textContent = 'Loading…';
      pill.className = 'pill';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Reading SNMP configuration…'));
      return;
    }
    if (app.snmpState === 'absent') {
      pill.textContent = 'route absent';
      pill.className = 'pill pill-quiet';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'GET /api/snmp is not exposed by this server.'));
      note.className = 'status-line';
      note.textContent = 'This build does not publish SNMP configuration over HTTP; use the document written by ocstream gen-config instead.';
      return;
    }
    if (app.snmpState === 'error' || !app.snmp) {
      pill.textContent = 'unavailable';
      pill.className = 'pill pill-bad';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'SNMP configuration could not be loaded.'));
      note.className = 'status-line bad';
      note.textContent = app.snmpError || 'GET /api/snmp did not answer.';
      return;
    }

    const data = app.snmp;
    const snmp = data.snmp && typeof data.snmp === 'object' ? data.snmp : {};
    const oids = data.snmp_oids && typeof data.snmp_oids === 'object' ? data.snmp_oids : {};
    const objectCount = oids.objects && typeof oids.objects === 'object' ? Object.keys(oids.objects).length : 0;
    const enabled = Boolean(snmp.enabled);
    const valid = Boolean(data.valid);

    const rows = [
      ['Agent', el('span', { class: `badge ${enabled ? 'badge-queued' : 'badge-waiting'}`, text: enabled ? 'enabled' : 'disabled' })],
      ['Community', el('code', { text: display(snmp.community) })],
      ['Trap target', snmp.trap_destination
        ? el('code', { text: String(snmp.trap_destination) })
        : el('span', { class: 'kv-muted', text: 'none configured' })],
      ['Enterprise base', el('code', { text: display(oids.enterprise_base) })],
      ['OID objects', el('span', { text: `${objectCount} mapped` })],
      ['Validation', valid
        ? el('span', { class: 'kv-ok', text: 'valid' })
        : el('span', { class: 'kv-bad', text: 'invalid' })],
    ];
    const frag = [];
    for (const [term, node] of rows) frag.push(el('dt', { text: term }), el('dd', {}, node));
    kv.replaceChildren(...frag);

    if (valid) {
      pill.textContent = enabled ? 'enabled · valid' : 'disabled · valid';
      pill.className = 'pill pill-ok';
      note.className = 'status-line ok';
      note.textContent = 'Agent and OID map pass validation. The placeholder enterprise number is documentation-only (IANA 32473) until replaced; SNMP packet processing is not part of this slice.';
    } else {
      pill.textContent = 'config invalid';
      pill.className = 'pill pill-bad';
      note.className = 'status-line bad';
      note.textContent = `Validation failed: ${data.error || 'unknown SNMP configuration error'}.`;
    }
  }

  function renderSnmp(force = false) {
    const sig = JSON.stringify({ state: app.snmpState, error: app.snmpError, snmp: app.snmp });
    if (!force && sig === app.sig.snmp) return;
    app.sig.snmp = sig;
    fillSnmpPanel('snmp-pill', 'snmp-kv', 'snmp-note');
    fillSnmpPanel('settings-snmp-pill', 'settings-snmp-kv', 'settings-snmp-note');
  }

  /* ---------- Outbound event webhooks (Settings tab) ---------- */

  function webhookEventOptions() {
    const events = Array.isArray(app.webhookEvents) && app.webhookEvents.length
      ? app.webhookEvents
      : ['package.materialization.completed', 'package.materialization.failed', 'live.publish.started', 'live.publish.completed', 'live.publish.failed', 'live.publish.stopped', 'channel.created', 'channel.started', 'channel.stopped'];
    return ['*'].concat(events.filter((item) => item !== '*' && item !== 'webhook.test'));
  }

  function renderWebhookEvents() {
    const host = $('webhook-events');
    if (!host) return;
    const selected = new Set(Array.isArray(app.webhookSelectedEvents) ? app.webhookSelectedEvents : ['*']);
    const all = selected.has('*');
    const toggle = (eventType, checked) => {
      if (eventType === '*') {
        app.webhookSelectedEvents = checked ? ['*'] : webhookEventOptions().filter((item) => item !== '*');
      } else {
        const next = new Set(app.webhookSelectedEvents.filter((item) => item !== '*'));
        if (checked) next.add(eventType); else next.delete(eventType);
        app.webhookSelectedEvents = Array.from(next);
      }
      renderWebhookEvents();
    };
    const nodes = webhookEventOptions().map((eventType) => {
      const label = eventType === '*' ? 'All events (*)' : eventType;
      const checked = eventType === '*' ? all : (all || selected.has(eventType));
      return el('label', { class: 'check-row' },
        el('input', {
          type: 'checkbox',
          checked,
          disabled: all && eventType !== '*',
          'data-webhook-event': eventType,
          onchange: (event) => toggle(eventType, event.target.checked),
        }),
        el('span', { text: label }));
    });
    host.replaceChildren(...nodes);
    if (currentLang() === 'zh-Hant') translateTree(host);
  }

  function renderWebhooks() {
    const list = $('webhook-list');
    const empty = $('webhook-empty');
    const body = $('webhook-deliveries-body');
    const count = $('webhook-count');
    const note = $('webhook-deliveries-note');
    if (!list || !empty || !body) return;
    const hooks = Array.isArray(app.webhooks) ? app.webhooks : [];
    if (!hooks.length) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...hooks.map((hook) => {
        const stats = hook.stats && typeof hook.stats === 'object' ? hook.stats : {};
        const events = Array.isArray(hook.events) ? hook.events.join(', ') : '*';
        return el('li', { class: 'entity-item scheduled-item', dataset: { webhookId: String(hook.id) } },
          el('div', { class: 'scheduled-main' },
            el('div', {},
              el('span', { class: 'entity-name', text: `#${hook.id} · ${String(hook.name || '')} ` }),
              el('span', { class: `badge ${hook.enabled ? 'badge-queued' : 'badge-waiting'}`, text: hook.enabled ? 'Enabled' : 'Disabled' })),
            el('span', { class: 'entity-sub', text: String(hook.url || '') }),
            el('span', { class: 'entity-sub webhook-events', text: `Events: ${events}` }),
            el('span', { class: 'entity-sub', text: `delivered ${Number(stats.delivered || 0)} · failed ${Number(stats.failed || 0)} · dropped ${Number(stats.dropped || 0)} · attempts ${Number(stats.attempts || 0)}` })),
          el('div', { class: 'scheduled-actions' },
            el('button', { class: 'btn btn-sm', type: 'button', title: 'Edit webhook.', onclick: () => editWebhook(hook.id) }, 'Edit'),
            el('button', { class: 'btn btn-sm', type: 'button', title: 'Queue a signed test delivery.', onclick: () => testWebhook(hook.id) }, 'Test delivery'),
            el('button', { class: 'btn btn-sm btn-danger', type: 'button', title: 'Remove this webhook.', onclick: () => removeWebhook(hook.id) }, 'Remove')));
      }));
    }
    const deliveries = Array.isArray(app.webhookDeliveries) ? app.webhookDeliveries : [];
    if (count) count.textContent = String(deliveries.length);
    if (deliveries.length) {
      body.replaceChildren(...deliveries.map((entry) => {
        const finished = Number(entry.completed_ms || entry.enqueued_ms || 0);
        let when = '—';
        try { if (finished) when = new Date(finished).toLocaleTimeString([], { hour12: false }); } catch (_) { /* keep dash */ }
        const status = String(entry.status || 'failed');
        const statusText = status === 'delivered' ? 'delivered' : status === 'dropped' ? 'dropped' : 'failed';
        const detail = entry.error ? String(entry.error) : (entry.test ? 'Test delivery' : `${String(entry.webhook_name || '')} #${entry.webhook_id}`);
        return el('tr', {},
          el('td', { text: when }),
          el('td', {}, el('code', { text: String(entry.event_type || '') })),
          el('td', {}, el('span', { class: `badge ${status === 'delivered' ? 'badge-complete' : 'badge-failed'}`, text: statusText })),
          el('td', { text: String(entry.attempts ?? 0) }),
          el('td', { text: entry.http_status == null ? '—' : String(entry.http_status) }),
          el('td', { text: detail }));
      }));
    } else {
      body.replaceChildren(el('tr', {}, el('td', { colspan: '6', text: app.webhookError ? `Load webhooks failed: ${app.webhookError}` : 'No deliveries yet.' })));
    }
    if (note) {
      note.className = app.webhookError ? 'status-line bad' : 'status-line';
      note.textContent = app.webhookError
        ? `Load webhooks failed: ${app.webhookError}`
        : `${deliveries.length} shown of ${Number(app.webhookRetained ?? deliveries.length)} retained (newest first, max ${Number(app.webhookBound ?? 200)}).`;
    }
    if (currentLang() === 'zh-Hant') translateTree($('settings-panel-webhooks'));
  }

  async function loadWebhooks() {
    try {
      const [listReply, deliveryReply] = await Promise.all([
        fetchJson('/api/webhooks'),
        fetchJson('/api/webhooks/deliveries?limit=25'),
      ]);
      app.webhookEvents = Array.isArray(listReply && listReply.events) ? listReply.events : [];
      app.webhooks = Array.isArray(listReply && listReply.webhooks) ? listReply.webhooks : [];
      app.webhookDeliveries = Array.isArray(deliveryReply && deliveryReply.deliveries) ? deliveryReply.deliveries : [];
      app.webhookRetained = Number(deliveryReply && deliveryReply.retained != null ? deliveryReply.retained : app.webhookDeliveries.length);
      app.webhookBound = Number(deliveryReply && deliveryReply.bound != null ? deliveryReply.bound : 200);
      app.webhookLoaded = true;
      app.webhookError = '';
    } catch (err) {
      app.webhookError = errorMessage(err);
      app.webhookLoaded = false;
    }
    renderWebhookEvents();
    renderWebhooks();
  }

  function resetWebhookForm() {
    app.webhookSelectedEvents = ['*'];
    $('webhook-id').value = '';
    $('webhook-name').value = '';
    $('webhook-url').value = '';
    $('webhook-secret').value = '';
    $('webhook-secret').placeholder = 'At least 8 characters';
    $('webhook-enabled').checked = true;
    const msg = $('webhook-msg');
    if (msg) { msg.textContent = ''; msg.className = 'form-msg'; }
    renderWebhookEvents();
    if (currentLang() === 'zh-Hant') translateTree($('webhook-form'));
  }

  function editWebhook(id) {
    const hook = (app.webhooks || []).find((item) => Number(item.id) === Number(id));
    if (!hook) return;
    app.webhookSelectedEvents = Array.isArray(hook.events) && hook.events.length ? hook.events.slice() : ['*'];
    $('webhook-id').value = String(hook.id);
    $('webhook-name').value = String(hook.name || '');
    $('webhook-url').value = String(hook.url || '');
    $('webhook-secret').value = '';
    $('webhook-secret').placeholder = 'Leave blank to keep the stored secret';
    $('webhook-enabled').checked = Boolean(hook.enabled);
    const msg = $('webhook-msg');
    msg.textContent = '';
    msg.className = 'form-msg';
    renderWebhookEvents();
    if (currentLang() === 'zh-Hant') translateTree($('webhook-form'));
    $('webhook-name').focus();
  }

  async function saveWebhook() {
    const msg = $('webhook-msg');
    msg.textContent = '';
    msg.className = 'form-msg';
    const invalid = (text) => {
      msg.textContent = text;
      msg.className = 'form-msg bad';
      if (currentLang() === 'zh-Hant') translateTree(msg);
    };
    const id = $('webhook-id').value.trim();
    const name = $('webhook-name').value.trim();
    const url = $('webhook-url').value.trim();
    const secret = $('webhook-secret').value;
    const enabled = $('webhook-enabled').checked;
    const events = Array.isArray(app.webhookSelectedEvents) ? app.webhookSelectedEvents.slice() : [];
    if (!name) return invalid('Name is required.');
    if (!/^https?:\/\/\S+$/i.test(url)) return invalid('Endpoint URL must start with http:// or https://.');
    if (!id && secret.length < 8) return invalid('Signing secret must be at least 8 characters.');
    if (id && secret && secret.length < 8) return invalid('Signing secret must be at least 8 characters (or leave blank to keep the stored secret).');
    if (!events.length) return invalid('Select at least one event (or "All events").');
    const payload = { name, url, events, enabled };
    if (secret) payload.secret = secret;
    const button = $('webhook-save');
    button.disabled = true;
    const label = button.textContent;
    button.textContent = t('Saving…');
    try {
      const requestOptions = {
        method: id ? 'PUT' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      };
      const reply = id
        ? await fetchJson(`/api/webhooks/${id}`, requestOptions)
        : await fetchJson('/api/webhooks', requestOptions);
      const savedId = reply && reply.webhook ? reply.webhook.id : id;
      resetWebhookForm();
      await loadWebhooks();
      msg.textContent = id ? `Webhook #${savedId} updated.` : `Webhook #${savedId} created.`;
      msg.className = 'form-msg ok';
      toast(msg.textContent, 'ok');
    } catch (err) {
      invalid(`Save failed: ${err.message}`);
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  async function testWebhook(id) {
    try {
      const reply = await fetchJson(`/api/webhooks/${id}/test`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ note: 'Test delivery from Settings' }),
      });
      const deliveryId = reply && reply.delivery_id ? reply.delivery_id : 'queued';
      toast(`Test delivery queued for webhook #${id} (${deliveryId}).`, 'ok');
      for (let attempt = 0; attempt < 10; attempt += 1) {
        await loadWebhooks();
        if ((app.webhookDeliveries || []).some((entry) => entry.id === deliveryId)) break;
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    } catch (err) {
      toast(`Test delivery failed — ${err.message}`, 'error');
    }
  }

  async function removeWebhook(id) {
    try {
      await fetchJson(`/api/webhooks/${id}`, { method: 'DELETE' });
      if ($('webhook-id').value === String(id)) resetWebhookForm();
      await loadWebhooks();
      toast(`Webhook #${id} removed.`, 'ok');
    } catch (err) {
      toast(`Remove webhook failed — ${err.message}`, 'error');
    }
  }

  /* ---------- Settings dialog ---------- */

  function selectSettingsTab(name, focusTab = false) {
    for (const tab of document.querySelectorAll('[data-settings-tab]')) {
      const active = tab.dataset.settingsTab === name;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', active ? 'true' : 'false');
      tab.tabIndex = active ? 0 : -1;
      if (active && focusTab) tab.focus();
    }
    for (const panel of document.querySelectorAll('[data-settings-panel]')) {
      panel.hidden = panel.dataset.settingsPanel !== name;
    }
  }

  function cloneJson(value) {
    return JSON.parse(JSON.stringify(value));
  }

  function fallbackSettings() {
    return {
      network: { interface: 'loopback', ws_port: 8083, rest_port: 18000 },
      external_resources: { resources: [] },
      notifications: { email_enabled: false, email: '', snmp_traps: false },
      thumbnails: { width: 320, height: 180, interval: 10 },
      social_accounts: { accounts: [] },
      audio_descriptions: { descriptions: [] },
      advanced: { log_level: 'info', debug: false },
    };
  }

  function settingsListItems(section, key) {
    if (!app.settingsDraft) return [];
    const sectionObj = configObject(app.settingsDraft[section]);
    const list = sectionObj[key];
    return Array.isArray(list) ? list : [];
  }

  function renderSettingsLists() {
    const renderList = (listId, emptyId, items, labelFn, removeFn) => {
      const list = $(listId);
      const empty = $(emptyId);
      if (!list || !empty) return;
      if (!items.length) {
        list.replaceChildren();
        empty.hidden = false;
        return;
      }
      empty.hidden = true;
      list.replaceChildren(...items.map((item, index) => el('li', { class: 'entity-item scheduled-item' },
        el('div', { class: 'scheduled-main' }, labelFn(item)),
        el('div', { class: 'scheduled-actions' },
          el('button', { class: 'btn btn-sm btn-danger', type: 'button', title: 'Remove this entry.', onclick: () => removeSettingsListItem('', '', index, removeFn) }, 'Remove')))));
    };
    renderList('settings-resources-list', 'settings-resources-empty', settingsListItems('external_resources', 'resources'), (item) => [
      el('span', { class: 'entity-name', text: String(item.name ?? '') }),
      el('span', { class: 'entity-sub', text: String(item.location ?? '') }),
    ], { section: 'external_resources', key: 'resources' });
    renderList('settings-social-list', 'settings-social-empty', settingsListItems('social_accounts', 'accounts'), (item) => [
      el('span', { class: 'entity-name', text: String(item.account ?? '') }),
      el('span', { class: 'entity-sub', text: String(item.provider ?? '') }),
    ], { section: 'social_accounts', key: 'accounts' });
    renderList('settings-audio-list', 'settings-audio-empty', settingsListItems('audio_descriptions', 'descriptions'), (item) => [
      el('span', { class: 'entity-name', text: String(item.name ?? '') }),
      el('span', { class: 'entity-sub', text: String(item.descriptor ?? '') }),
    ], { section: 'audio_descriptions', key: 'descriptions' });
  }

  function removeSettingsListItem(_section, _key, index, target) {
    if (!app.settingsDraft || !target) return;
    const list = cloneJson(settingsListItems(target.section, target.key));
    list.splice(index, 1);
    if (!app.settingsDraft[target.section] || typeof app.settingsDraft[target.section] !== 'object') app.settingsDraft[target.section] = {};
    app.settingsDraft[target.section][target.key] = list;
    renderSettingsLists();
  }

  function fillSettingsForm() {
    const s = app.settingsDraft || fallbackSettings();
    const network = configObject(s.network);
    $('settings-interface').value = network.interface === 'all' ? 'all' : 'loopback';
    $('settings-ws-port').value = Number.isFinite(Number(network.ws_port)) ? String(network.ws_port) : '8083';
    $('settings-rest-port').value = Number.isFinite(Number(network.rest_port)) ? String(network.rest_port) : '18000';
    const n = configObject(s.notifications);
    $('settings-notify-email-enabled').checked = Boolean(n.email_enabled);
    $('settings-notify-snmp').checked = Boolean(n.snmp_traps);
    $('settings-notify-email').value = typeof n.email === 'string' ? n.email : '';
    const t = configObject(s.thumbnails);
    $('settings-thumb-width').value = Number.isFinite(Number(t.width)) ? String(t.width) : '320';
    $('settings-thumb-height').value = Number.isFinite(Number(t.height)) ? String(t.height) : '180';
    $('settings-thumb-interval').value = Number.isFinite(Number(t.interval)) ? String(t.interval) : '10';
    const a = configObject(s.advanced);
    $('settings-log-level').value = ['debug', 'info', 'warn', 'error'].includes(a.log_level) ? a.log_level : 'info';
    $('settings-debug').checked = Boolean(a.debug);
    for (const id of ['settings-resource-name', 'settings-resource-location', 'settings-social-provider', 'settings-social-account', 'settings-audio-name', 'settings-audio-descriptor']) {
      $(id).value = '';
    }
    for (const id of ['settings-resource-msg', 'settings-social-msg', 'settings-audio-msg']) {
      $(id).textContent = '';
      $(id).className = 'form-msg';
    }
    renderSettingsLists();
  }

  async function openSettings() {
    closeMenus();
    try {
      const reply = await fetchJson('/api/settings');
      if (reply && reply.settings && typeof reply.settings === 'object') {
        app.settings = reply.settings;
        app.settingsLoaded = true;
        app.settingsError = '';
      }
    } catch (err) {
      if (!app.settings) app.settings = fallbackSettings();
      toast(`Using cached settings — ${err.message}`, 'error');
    }
    app.settingsDraft = cloneJson(app.settings || fallbackSettings());
    $('settings-msg').textContent = '';
    $('settings-msg').className = 'form-msg';
    fillSettingsForm();
    resetWebhookForm();
    await loadWebhooks();
    selectSettingsTab('network');
    openDialog('dialog-settings');
  }

  function addSettingsListItem(section, key, item, msgId, fields) {
    const msg = $(msgId);
    msg.className = 'form-msg';
    for (const [inputId, label] of fields) {
      if (!$(inputId).value.trim()) {
        msg.textContent = `${label} is required.`;
        msg.className = 'form-msg bad';
        $(inputId).focus();
        return;
      }
    }
    if (!app.settingsDraft) app.settingsDraft = fallbackSettings();
    const list = cloneJson(settingsListItems(section, key));
    list.push(item);
    if (!app.settingsDraft[section] || typeof app.settingsDraft[section] !== 'object') app.settingsDraft[section] = {};
    app.settingsDraft[section][key] = list;
    msg.textContent = 'Added to the draft; press Save to persist.';
    msg.className = 'form-msg ok';
    for (const [inputId] of fields) $(inputId).value = '';
    renderSettingsLists();
  }

  function handleResourceAdd() {
    const name = $('settings-resource-name').value.trim();
    const location = $('settings-resource-location').value.trim();
    addSettingsListItem('external_resources', 'resources', { name, location }, 'settings-resource-msg', [
      ['settings-resource-name', 'Resource name'],
      ['settings-resource-location', 'Resource location'],
    ]);
  }

  function handleSocialAdd() {
    const provider = $('settings-social-provider').value.trim();
    const account = $('settings-social-account').value.trim();
    addSettingsListItem('social_accounts', 'accounts', { provider, account }, 'settings-social-msg', [
      ['settings-social-provider', 'Provider'],
      ['settings-social-account', 'Account'],
    ]);
  }

  function handleAudioAdd() {
    const name = $('settings-audio-name').value.trim();
    const descriptor = $('settings-audio-descriptor').value.trim();
    addSettingsListItem('audio_descriptions', 'descriptions', { name, descriptor }, 'settings-audio-msg', [
      ['settings-audio-name', 'Name'],
      ['settings-audio-descriptor', 'Descriptor'],
    ]);
  }

  async function handleSettingsSave() {
    const msg = $('settings-msg');
    msg.textContent = '';
    msg.className = 'form-msg';
    const toInt = (id) => {
      const raw = $(id).value.trim();
      if (!/^\d+$/.test(raw)) return NaN;
      return Number(raw);
    };
    const wsPort = toInt('settings-ws-port');
    const restPort = toInt('settings-rest-port');
    const thumbWidth = toInt('settings-thumb-width');
    const thumbHeight = toInt('settings-thumb-height');
    const thumbInterval = toInt('settings-thumb-interval');
    const emailEnabled = $('settings-notify-email-enabled').checked;
    const email = $('settings-notify-email').value.trim();
    const invalid = (text) => {
      msg.textContent = text;
      msg.className = 'form-msg bad';
    };
    if (!(wsPort >= 1 && wsPort <= 65535)) return invalid('WebSocket port must be an integer in 1..=65535.');
    if (!(restPort >= 1 && restPort <= 65535)) return invalid('REST API port must be an integer in 1..=65535.');
    if (!(thumbWidth >= 16 && thumbWidth <= 7680)) return invalid('Thumbnail width must be an integer in 16..=7680.');
    if (!(thumbHeight >= 16 && thumbHeight <= 4320)) return invalid('Thumbnail height must be an integer in 16..=4320.');
    if (!(thumbInterval >= 1 && thumbInterval <= 3600)) return invalid('Thumbnail interval must be an integer in 1..=3600.');
    if (email && (!email.includes('@') || /\s/.test(email) || email.startsWith('@') || email.endsWith('@'))) {
      return invalid('Notification email must be a valid email address.');
    }
    if (emailEnabled && !email) return invalid('Notification email is required when email notifications are enabled.');
    const payload = {
      network: { interface: $('settings-interface').value, ws_port: wsPort, rest_port: restPort },
      external_resources: { resources: cloneJson(settingsListItems('external_resources', 'resources')) },
      notifications: { email_enabled: emailEnabled, email, snmp_traps: $('settings-notify-snmp').checked },
      thumbnails: { width: thumbWidth, height: thumbHeight, interval: thumbInterval },
      social_accounts: { accounts: cloneJson(settingsListItems('social_accounts', 'accounts')) },
      audio_descriptions: { descriptions: cloneJson(settingsListItems('audio_descriptions', 'descriptions')) },
      advanced: { log_level: $('settings-log-level').value, debug: $('settings-debug').checked },
    };
    const button = $('settings-save');
    button.disabled = true;
    const label = button.textContent;
    button.textContent = 'Saving…';
    try {
      const reply = await fetchJson('/api/settings', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (reply && reply.settings && typeof reply.settings === 'object') {
        app.settings = reply.settings;
        app.settingsLoaded = true;
        app.settingsDraft = cloneJson(reply.settings);
      }
      closeDialog('dialog-settings');
      toast('Settings saved.', 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Save settings failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  /* ---------- System menu actions: export / import / logs / about / password ---------- */

  function downloadJson(data, filename) {
    const blob = new Blob([JSON.stringify(data, null, 2) + '\n'], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const anchor = el('a', { href: url, download: filename });
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1500);
  }

  async function exportConfiguration() {
    closeMenus();
    try {
      const [channelsRes, outputsRes, settingsRes, sourcesRes, programsRes, schedulesRes] = await Promise.all([
        fetchJson('/api/channels'),
        fetchJson('/api/outputs/config'),
        fetchJson('/api/settings'),
        fetchJson('/api/sources'),
        fetchJson('/api/programs'),
        fetchJson('/api/schedules'),
      ]);
      const doc = {
        format: 'opencapture-stream/configuration@1',
        product: 'OpenCapture Stream',
        version: app.version || '0.1.0',
        exported_at: new Date().toISOString(),
        channels: Array.isArray(channelsRes.channels) ? channelsRes.channels : [],
        outputs: outputsRes.outputs && typeof outputsRes.outputs === 'object' ? outputsRes.outputs : {},
        settings: settingsRes.settings && typeof settingsRes.settings === 'object' ? settingsRes.settings : {},
        sources: Array.isArray(sourcesRes.sources) ? sourcesRes.sources : [],
        programs: Array.isArray(programsRes.programs) ? programsRes.programs : [],
        schedules: Array.isArray(schedulesRes.schedules) ? schedulesRes.schedules : [],
      };
      downloadJson(doc, 'opencapture-stream-config.json');
      toast(`Exported configuration: ${doc.channels.length} channel(s), ${doc.sources.length} source(s), ${doc.programs.length} program(s), ${doc.schedules.length} schedule(s), outputs and settings.`, 'ok');
    } catch (err) {
      toast(`Export failed — ${err.message}`, 'error');
    }
  }

  function handleImportFile(event) {
    const input = event.target;
    const file = input.files && input.files[0];
    if (!file) return;
    file.text().then(async (text) => {
      let doc;
      try {
        doc = JSON.parse(text);
      } catch (err) {
        throw new Error(`not valid JSON (${err.message})`);
      }
      if (!doc || typeof doc !== 'object' || Array.isArray(doc)) throw new Error('expected a JSON object');
      const payload = {};
      if (doc.outputs !== undefined) {
        if (!doc.outputs || typeof doc.outputs !== 'object' || Array.isArray(doc.outputs)) throw new Error("'outputs' must be an object");
        payload.outputs = doc.outputs;
      }
      if (doc.settings !== undefined) {
        if (!doc.settings || typeof doc.settings !== 'object' || Array.isArray(doc.settings)) throw new Error("'settings' must be an object");
        payload.settings = doc.settings;
      }
      for (const key of ['sources', 'programs', 'schedules']) {
        if (doc[key] !== undefined) {
          if (!Array.isArray(doc[key])) throw new Error(`'${key}' must be an array`);
          payload[key] = doc[key];
        }
      }
      if (Object.keys(payload).length === 0) {
        throw new Error("expected at least one of 'outputs', 'settings', 'sources', 'programs', 'schedules'");
      }
      const reply = await fetchJson('/api/config/import', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      const applied = reply && Array.isArray(reply.applied) ? reply.applied : Object.keys(payload);
      app.outputsFormDirty = false;
      app.importedSecretPresent = false;
      app.sig.outputs = '';
      app.sig.schedules = '';
      app.sig.sources = '';
      app.sig.programs = '';
      await refreshAll();
      toast(`Configuration imported: ${applied.join(', ')}.`, 'ok');
    }).catch((err) => {
      toast(`Import failed — ${err.message}.`, 'error');
    }).finally(() => {
      input.value = '';
    });
  }

  async function downloadSystemLogs() {
    closeMenus();
    try {
      const [snmp, workers, channelsRes, sourcesRes, programsRes, schedulesRes] = await Promise.all([
        fetchJson('/api/snmp'),
        fetchJson('/api/workers'),
        fetchJson('/api/channels'),
        fetchJson('/api/sources'),
        fetchJson('/api/programs'),
        fetchJson('/api/schedules'),
      ]);
      const doc = {
        format: 'opencapture-stream/system-log@1',
        captured_at: new Date().toISOString(),
        product: 'OpenCapture Stream',
        version: app.version || '0.1.0',
        endpoint: location.host,
        workers: { active: workers.active, total: workers.total, rows: workers.workers },
        channels: Array.isArray(channelsRes.channels) ? channelsRes.channels : [],
        sources: Array.isArray(sourcesRes.sources) ? sourcesRes.sources : [],
        programs: Array.isArray(programsRes.programs) ? programsRes.programs : [],
        schedules: Array.isArray(schedulesRes.schedules) ? schedulesRes.schedules : [],
        snmp,
      };
      downloadJson(doc, 'opencapture-stream-system-log.json');
      toast('System log snapshot downloaded (/api/snmp, /api/workers, channels, sources, programs, schedules).', 'ok');
    } catch (err) {
      toast(`System log download failed — ${err.message}.`, 'error');
    }
  }

  function openAbout() {
    closeMenus();
    updateStaticInfo();
    openDialog('dialog-about');
  }

  function openPasswordDialog() {
    closeMenus();
    $('password-msg').textContent = '';
    $('password-old').value = '';
    $('password-new').value = '';
    $('password-username').value = app.session ? app.session.username : DEMO_USERNAME;
    const note = $('password-note');
    if (note) {
      note.textContent = app.session && app.session.demo
        ? 'Local demo fallback: no server users are configured, so password changes are simulated in this browser only.'
        : 'Stored accounts verify the current password on the server and store a new PBKDF2 hash; all existing sessions for the account are revoked and this session receives a fresh token.';
    }
    openDialog('dialog-password');
    $('password-old').focus();
  }

  async function handlePasswordSubmit(event) {
    event.preventDefault();
    const oldPass = $('password-old').value;
    const newPass = $('password-new').value;
    const msg = $('password-msg');
    msg.className = 'form-msg bad';
    if (!oldPass || !newPass) {
      msg.textContent = 'Enter both the old and the new password.';
      return;
    }
    if (newPass === oldPass) {
      msg.textContent = 'Choose a new password different from the old one.';
      return;
    }
    if (!app.session) {
      msg.textContent = 'Sign in first to change the password.';
      return;
    }
    if (app.session.demo || app.session.demo === undefined && !app.session.token) {
      msg.textContent = '';
      $('password-old').value = '';
      $('password-new').value = '';
      closeDialog('dialog-password');
      toast('Demo session: no server password exists while the user store is empty; password change was not sent.', 'info');
      return;
    }
    const submit = event.target && event.target.querySelector ? event.target.querySelector('button[type="submit"]') : null;
    if (submit) submit.disabled = true;
    try {
      const reply = await fetchJson('/api/password', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ old_password: oldPass, new_password: newPass }),
      });
      if (reply && reply.token) {
        app.session.token = String(reply.token);
        app.session.expiresAt = Number(reply.expires_at_ms) || app.session.expiresAt;
        app.session.role = String(reply.role || app.session.role || '');
        app.session.apiAccess = reply.api_access !== false;
        saveSession(app.session);
        updateStaticInfo();
      }
      msg.textContent = '';
      $('password-old').value = '';
      $('password-new').value = '';
      closeDialog('dialog-password');
      toast('Password changed. Other sessions for this account were revoked.', 'ok');
    } catch (err) {
      msg.textContent = err && err.status === 403
        ? 'Current password is incorrect.'
        : `Password change failed — ${err.message || err}`;
    } finally {
      if (submit) submit.disabled = false;
    }
  }

  /* ---------- Command Protocol console (POST /api/command) ---------- */

  function updatePresetActive(command) {
    for (const button of $('command-presets').querySelectorAll('.preset')) {
      button.classList.toggle('active', button.dataset.command === command);
    }
  }

  async function runConsole(fromUser = false) {
    if (fromUser) app.consoleTouched = true;

    const command = $('console-command').value.trim();
    const identText = $('console-identifier').value.trim();
    const dataText = $('console-data').value.trim();
    const msg = $('console-msg');
    msg.textContent = '';
    msg.className = 'form-msg';

    let identifier = null;
    if (identText !== '') {
      try {
        identifier = JSON.parse(identText);
      } catch (_) {
        identifier = identText;
      }
    }

    let data = null;
    if (dataText !== '') {
      try {
        data = JSON.parse(dataText);
      } catch (err) {
        msg.textContent = `Data is not valid JSON: ${err.message}`;
        msg.className = 'form-msg bad';
        return;
      }
    }
    if (!command) {
      msg.textContent = 'Enter a command name.';
      msg.className = 'form-msg bad';
      return;
    }

    const requestFrame = { command, data, identifier };
    $('console-request').textContent = JSON.stringify(requestFrame, null, 2);
    updatePresetActive(command);
    $('console-hint').textContent = 'Sending to POST /api/command…';
    try {
      const reply = await fetchJson('/api/command', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(requestFrame),
      });
      const shown = reply && Array.isArray(reply.replies) ? reply.replies : reply;
      $('console-reply').textContent = JSON.stringify(shown, null, 2);
      $('console-hint').textContent = 'Reply returned by POST /api/command (src/protocol.rs). The standalone WebSocket listener is available via ocstream serve-ws <port>.';
    } catch (err) {
      const frame = { command, identifier, data: { Description: `request failed: ${err.message}` } };
      $('console-reply').textContent = JSON.stringify(frame, null, 2);
      $('console-hint').textContent = 'POST /api/command failed; no reply was received.';
    }
  }

  function buildPresets() {
    const wrap = $('command-presets');
    const list = $('command-list');
    wrap.replaceChildren(...COMMANDS.map((name) => el('button', {
      type: 'button',
      class: 'preset',
      'data-command': name,
      title: `Fill the console with ${name}`,
      text: name,
    })));
    list.replaceChildren(...COMMANDS.map((name) => el('option', { value: name })));
  }

  function applyPreset(name) {
    if (!COMMANDS.includes(name)) return;
    $('console-command').value = name;
    const preset = PRESET_DATA[name] || {};
    $('console-data').value = Object.keys(preset).length === 0 ? '{}' : JSON.stringify(preset);
    if (!$('console-identifier').value.trim()) $('console-identifier').value = 'ui-demo-1';
    runConsole(true);
  }

  /* ---------- event wiring ---------- */

  function browseResourceForNewMaterial() {
    const program = currentProgram();
    if (!program) return;
    if (app.depth.rendition < 0 || app.depth.segment < 0) {
      toast('Select a segment first.', 'error');
      return;
    }
    openResourceBrowser((name) => {
      openMaterialDialog(program, app.depth.rendition, app.depth.segment, null, resourceKindOf(name), name);
    }, '');
  }

  function bindEvents() {
    window.addEventListener('hashchange', applyRoute);

    // Sign In
    $('signin-form').addEventListener('submit', handleSignIn);
    for (const id of ['signin-username', 'signin-password']) {
      $(id).addEventListener('input', () => {
        $('signin-error').textContent = '';
      });
    }

    // Header menus
    $('account-button').addEventListener('click', (event) => {
      event.stopPropagation();
      toggleMenu('account-button', 'account-menu');
    });
    $('overflow-button').addEventListener('click', (event) => {
      event.stopPropagation();
      toggleMenu('overflow-button', 'overflow-menu');
    });
    $('menu-change-password').addEventListener('click', openPasswordDialog);
    $('menu-sign-out').addEventListener('click', signOut);
    $('menu-export').addEventListener('click', exportConfiguration);
    $('menu-import').addEventListener('click', () => {
      closeMenus();
      const input = $('import-file');
      input.value = '';
      input.click();
    });
    $('menu-settings').addEventListener('click', openSettings);
    $('menu-logs').addEventListener('click', downloadSystemLogs);
    $('menu-about').addEventListener('click', openAbout);
    $('menu-upload-assets').addEventListener('click', openAssetsDialog);
    $('import-file').addEventListener('change', handleImportFile);

    document.addEventListener('click', (event) => {
      const closer = event.target.closest('[data-close-dialog]');
      if (closer) {
        const dialog = closer.closest('dialog');
        if (dialog) dialog.close();
        return;
      }
      if (!event.target.closest('.menu-wrap')) closeMenus();
      if (!event.target.closest('.stream-toolbar')) hideStreamMenu();
    });

    for (const dialog of document.querySelectorAll('dialog.modal')) {
      dialog.addEventListener('click', (event) => {
        if (event.target === dialog) dialog.close();
      });
    }
    $('dialog-channel').addEventListener('close', () => {
      $('channel-dialog-msg').textContent = '';
    });

    document.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape') return;
      closeMenus();
      const anyDialogOpen = Boolean(document.querySelector('dialog.modal[open]'));
      if (!anyDialogOpen && !$('console-drawer').hidden) closeConsole();
    });

    // Console drawer
    $('nav-console').addEventListener('click', openConsole);
    $('footer-console').addEventListener('click', openConsole);
    $('console-close').addEventListener('click', closeConsole);
    $('console-backdrop').addEventListener('click', closeConsole);

    // Channels
    $('channel-add-button').addEventListener('click', () => openChannelDialog('create'));
    $('channel-configure-button').addEventListener('click', () => openChannelDialog('create'));
    $('channel-empty-configure').addEventListener('click', () => openChannelDialog('create'));
    $('channel-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-channel-id]');
      if (!item) return;
      selectChannel(Number(item.dataset.channelId));
    });
    for (const [id, action] of [['action-start', 'start'], ['action-stop', 'stop'], ['action-complete', 'complete']]) {
      $(id).addEventListener('click', () => {
        if (app.selectedChannel !== null) channelAction(app.selectedChannel, action);
      });
    }
    $('detail-edit').addEventListener('click', () => {
      const channel = findChannel(app.selectedChannel);
      if (channel) openChannelDialog('edit', channel);
    });
    $('detail-schedule').addEventListener('click', openScheduleDialog);
    $('channel-captioning-button').addEventListener('click', () => {
      const channel = findChannel(app.selectedChannel);
      if (channel) openCaptionPreviewDialog(channel);
    });
    $('channel-program-configure').addEventListener('click', () => {
      const channel = findChannel(app.selectedChannel);
      if (channel) openChannelDialog('edit', channel);
    });
    $('channel-program-schedule').addEventListener('click', openScheduleDialog);
    $('channel-package-preview').addEventListener('click', () => {
      const channel = findChannel(app.selectedChannel);
      if (!channel) return;
      const matches = packagesForChannel(channel);
      const pkg = matches[0] || currentPackage();
      if (!pkg) { toast('No package assigned to this channel. Add one in Configure Channel or on the Packages screen.', 'error'); return; }
      openPackagePreview(pkg);
    });
    $('channel-package-manage').addEventListener('click', () => { location.hash = '#/live/packages'; });
    $('channel-package-schedule').addEventListener('click', openScheduleDialog);
    $('channel-dialog-package-add').addEventListener('click', () => {
      const input = $('channel-dialog-package');
      const name = input.value.trim();
      if (!name) { input.focus(); return; }
      if (!app.channelDialogPackages.includes(name)) app.channelDialogPackages.push(name);
      input.value = '';
      renderChannelDialogPackages();
    });
    $('caption-preview-copy').addEventListener('click', () => copyTextToClipboard($('caption-preview-url').value, 'Captioning preview URL copied.'));
    $('caption-preview-open').addEventListener('click', () => {
      const url = $('caption-preview-url').value;
      if (url) window.open(url, '_blank', 'noopener');
    });
    $('caption-preview-start').addEventListener('click', startDialogCaptionPreview);
    $('caption-file').addEventListener('change', handleCaptionFileImport);
    $('caption-save').addEventListener('click', saveChannelCaptionsFromDialog);
    $('caption-clear').addEventListener('click', clearChannelCaptionsFromDialog);
    $('caption-export-scc').addEventListener('click', () => exportChannelCaptions('scc'));
    $('caption-export-vtt').addEventListener('click', () => exportChannelCaptions('vtt'));
    $('caption-export-srt').addEventListener('click', () => exportChannelCaptions('srt'));
    $('dialog-caption-preview').addEventListener('close', stopDialogCaptionPreview);
    $('dialog-channel').addEventListener('close', () => {
      $('channel-dialog-msg').textContent = '';
    });
    $('channel-dialog-form').addEventListener('submit', handleChannelDialogSubmit);
    document.querySelector('#channel-detail .tabs').addEventListener('click', (event) => {
      const tab = event.target.closest('[data-channel-tab]');
      if (tab) selectChannelTab(tab.dataset.channelTab);
    });
    wireTablist(document.querySelector('#channel-detail .tabs'), '[data-channel-tab]', (tab) => selectChannelTab(tab.dataset.channelTab));

    // Sources
    $('source-add-button').addEventListener('click', startNewSource);
    $('source-form').addEventListener('submit', handleSourceSubmit);
    $('source-cancel').addEventListener('click', startNewSource);
    $('source-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-source-id]');
      if (item) selectSource(Number(item.dataset.sourceId));
    });
    $('source-stats-button').addEventListener('click', showSourceStatistics);
    $('source-edit-button').addEventListener('click', () => {
      const source = app.sources.find((item) => item && item.id === app.selectedSource);
      if (source) startEditSource(source);
    });
    $('source-remove-button').addEventListener('click', deleteSelectedSource);
    $('source-audio-add').addEventListener('click', () => addSourceTrack('audio_tracks'));
    $('source-text-add').addEventListener('click', () => addSourceTrack('text_tracks'));

    // Programs
    $('program-add-button').addEventListener('click', startNewProgram);
    $('program-form').addEventListener('submit', handleProgramSubmit);
    $('program-cancel').addEventListener('click', startNewProgram);
    $('program-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-program-id]');
      if (item) selectProgram(Number(item.dataset.programId));
    });
    $('program-edit-button').addEventListener('click', () => {
      const program = app.programs.find((item) => item && item.id === app.selectedProgram);
      if (program) startEditProgram(program);
    });
    $('program-copy-button').addEventListener('click', copySelectedProgram);
    $('program-remove-button').addEventListener('click', deleteSelectedProgram);
    $('rendition-add-button').addEventListener('click', () => {
      const program = currentProgram();
      if (program) openRenditionDialog(program, null);
    });
    $('rendition-form').addEventListener('submit', handleRenditionSubmit);
    $('rendition-audio-add').addEventListener('click', () => addAudioTrackRow({
      name: `Rendition audio track ${document.querySelectorAll('#rendition-audio-tracks .audio-track-row').length + 1}`,
      language: 'en', channels: 2, description: '',
    }));
    $('segment-form').addEventListener('submit', handleSegmentSubmit);
    $('material-form').addEventListener('submit', handleMaterialSubmit);
    $('material-browse').addEventListener('click', () => openResourceBrowser((name) => {
      $('material-resource').value = name;
      if (!$('material-label').value.trim()) $('material-label').value = name;
    }, $('material-resource').value.trim()));
    $('segment-active-button').addEventListener('click', () => {
      const program = currentProgram();
      if (program) makeSegmentActive(program, app.depth.rendition, app.depth.segment);
    });
    $('segment-conditions-button').addEventListener('click', openTriggerDialog);
    $('segment-edit-button').addEventListener('click', () => {
      const program = currentProgram();
      if (program) openSegmentDialog(program, app.depth.rendition, app.depth.segment);
    });
    $('segment-remove-button').addEventListener('click', () => {
      const program = currentProgram();
      if (program) removeSegment(program, app.depth.rendition, app.depth.segment);
    });
    $('segment-material-add').addEventListener('click', () => {
      const program = currentProgram();
      if (program) openMaterialDialog(program, app.depth.rendition, app.depth.segment, null, 'image');
    });
    $('segment-material-browse').addEventListener('click', browseResourceForNewMaterial);
    $('program-browse-assets').addEventListener('click', browseResourceForNewMaterial);
    $('preview-guides-toggle').addEventListener('click', () => { app.depth.guides = !app.depth.guides; renderPrograms(true); });
    $('preview-labels-toggle').addEventListener('click', () => { app.depth.labels = !app.depth.labels; renderPrograms(true); });
    $('trigger-save').addEventListener('click', saveTriggerConditions);

    // Resource browser
    $('resource-browser-filter').addEventListener('input', () => {
      app.resourceQuery = $('resource-browser-filter').value.trim();
      renderResourceBrowser();
    });
    $('resource-browser-kind').addEventListener('change', () => {
      app.resourceKindFilter = $('resource-browser-kind').value;
      renderResourceBrowser();
    });
    $('resource-browser-upload').addEventListener('click', openAssetsDialog);
    $('resource-browser-select').addEventListener('click', handleResourceSelect);

    // Encoders
    $('encoder-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-encoder-id]');
      if (item) selectEncoder(Number(item.dataset.encoderId));
    });
    $('encoder-add-button').addEventListener('click', () => openEncoderDialog(null));
    $('encoder-edit-button').addEventListener('click', () => {
      const encoder = currentEncoder();
      if (encoder) openEncoderDialog(encoder);
    });
    $('encoder-copy-button').addEventListener('click', copySelectedEncoder);
    $('encoder-remove-button').addEventListener('click', removeSelectedEncoder);
    $('encoder-form').addEventListener('submit', handleEncoderSubmit);
    $('stream-form').addEventListener('submit', handleStreamSubmit);
    $('stream-video-codec').addEventListener('change', () => syncStreamCodecFields(''));
    $('stream-audio-codec').addEventListener('change', () => syncStreamCodecFields(''));
    $('encoder-add-stream').addEventListener('click', (event) => {
      event.stopPropagation();
      const menu = $('encoder-stream-menu');
      const willOpen = menu.hidden;
      menu.hidden = !willOpen;
      $('encoder-add-stream').setAttribute('aria-expanded', willOpen ? 'true' : 'false');
    });
    $('encoder-stream-menu').addEventListener('click', (event) => {
      const presetButton = event.target.closest('[data-add-preset]');
      if (presetButton) { addStreamFromPreset(presetButton.dataset.addPreset); return; }
      const actionButton = event.target.closest('[data-stream-action]');
      if (!actionButton) return;
      const action = actionButton.dataset.streamAction;
      if (action === 'custom') {
        hideStreamMenu();
        const encoder = currentEncoder();
        if (encoder) openStreamDialog(encoder, null);
      } else if (action === 'all') {
        addStreamFromPreset('*');
      }
    });
    $('encoder-custom-stream').addEventListener('click', () => {
      const encoder = currentEncoder();
      if (encoder) openStreamDialog(encoder, null);
    });

    // Assets dialog
    $('asset-form').addEventListener('submit', handleAssetUpload);

    // Schedule + event dialogs
    $('calendar-prev').addEventListener('click', () => shiftCalendarMonth(-1));
    $('calendar-next').addEventListener('click', () => shiftCalendarMonth(1));
    $('schedule-form').addEventListener('submit', handleScheduleSubmit);
    $('event-save').addEventListener('click', handleEventSave);
    $('schedule-date').addEventListener('change', () => {
      const value = $('schedule-date').value;
      if (value) {
        app.selectedScheduleDate = value;
        const parts = value.split('-').map(Number);
        if (parts.length === 3 && parts.every(Number.isFinite)) app.calendarMonth = new Date(parts[0], parts[1] - 1, 1);
        renderCalendar();
      }
    });

    // Packages: packages, variants, config editor, preview, materialization
    $('package-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-package-id]');
      if (item) selectPackage(Number(item.dataset.packageId));
    });
    $('package-add-button').addEventListener('click', () => openPackageDialog(null));
    $('package-edit-button').addEventListener('click', () => { const pkg = currentPackage(); if (pkg) openPackageDialog(pkg); });
    $('package-copy-button').addEventListener('click', copySelectedPackage);
    $('package-remove-button').addEventListener('click', removeSelectedPackage);
    $('package-preview-button').addEventListener('click', () => { const pkg = currentPackage(); if (pkg) openPackagePreview(pkg); });
    $('package-form').addEventListener('submit', handlePackageSubmit);
    $('variant-add-button').addEventListener('click', () => { const pkg = currentPackage(); if (pkg) openVariantDialog(pkg, null); });
    $('variant-form').addEventListener('submit', handleVariantSubmit);
    $('package-config-save').addEventListener('click', savePackageConfig);
    $('package-config-reset').addEventListener('click', resetPackageConfigForm);
    $('package-config-json').addEventListener('input', () => {
      app.packageConfigDirty = true;
      $('package-config-msg').textContent = '';
      $('package-config-msg').className = 'form-msg';
    });
    $('package-materialize-button').addEventListener('click', () => { const pkg = currentPackage(); if (pkg) materializePackageById(pkg.id); });
    $('package-materialize-refresh').addEventListener('click', () => { const pkg = currentPackage(); if (pkg) fetchMaterializeStatus(pkg.id, {}); });
    $('package-preview-variant').addEventListener('change', () => {
      app.packagePreview.variantId = $('package-preview-variant').value;
      renderPackagePreview();
    });
    $('package-preview-ecc').addEventListener('change', () => {
      renderPackageQr($('package-preview-url').value);
    });
    $('package-preview-copy').addEventListener('click', () => copyTextToClipboard($('package-preview-url').value, 'Preview URL copied.'));
    $('package-preview-reload').addEventListener('click', () => { if (Number.isInteger(app.packagePreview.packageId)) loadPackagePreview(app.packagePreview.packageId, app.packagePreview.variantId); });
    $('package-preview-materialize').addEventListener('click', () => {
      if (Number.isInteger(app.packagePreview.packageId)) materializePackageById(app.packagePreview.packageId);
    });

    // Live publish jobs (Packages screen panel)
    $('live-publish-form').addEventListener('submit', handleLivePublishSubmit);
    $('live-publish-refresh').addEventListener('click', () => refreshLivePublish({}));
    $('live-publish-stop').addEventListener('click', () => controlLivePublish('stop'));
    $('live-publish-cancel').addEventListener('click', () => controlLivePublish('cancel'));
    $('live-publish-jobs').addEventListener('click', (event) => {
      const item = event.target.closest('[data-live-job-id]');
      if (!item) return;
      app.livePublish.selectedId = Number(item.dataset.liveJobId);
      renderLivePublish();
    });

    // Schedule + event dialog + language + caption preview screen
    $('schedule-event-add').addEventListener('click', () => openEventDialog(null, false));
    $('event-schedule').addEventListener('change', syncEventMonthlyFields);
    $('event-monthly-mode').addEventListener('change', syncEventMonthlyFields);
    $('language-select').addEventListener('change', () => applyLanguage($('language-select').value));
    $('captions-start').addEventListener('click', startCaptionPreview);
    $('captions-mute').addEventListener('click', () => {
      app.captionMuted = !app.captionMuted;
      $('captions-mute').textContent = app.captionMuted ? 'Unmute' : 'Mute';
      $('captions-mute').setAttribute('aria-pressed', app.captionMuted ? 'true' : 'false');
      $('captions-mute').classList.toggle('is-on', app.captionMuted);
      $('captions-video').muted = app.captionMuted;
    });
    $('captions-back').addEventListener('click', () => {
      app.selectedChannel = app.captions.channelId;
      location.hash = '#/live/channels';
    });

    // Packages / outputs form
    $('outputs-form').addEventListener('submit', (event) => {
      event.preventDefault();
      saveOutputs();
    });
    $('outputs-validate').addEventListener('click', () => validateOutputsForm(true));
    $('outputs-preview-button').addEventListener('click', () => openPackagePreview(null));
    $('outputs-reset').addEventListener('click', resetOutputsForm);
    for (const id of ['output-mode', 'output-bucket', 'output-endpoint', 'output-access-key', 'output-secret']) {
      const handler = () => {
        app.outputsFormDirty = true;
        $('outputs-form-msg').textContent = '';
        $('outputs-form-msg').className = 'form-msg';
      };
      $(id).addEventListener('input', handler);
      $(id).addEventListener('change', handler);
    }

    // Settings dialog
    document.querySelector('.settings-tabs').addEventListener('click', (event) => {
      const tab = event.target.closest('[data-settings-tab]');
      if (!tab) return;
      selectSettingsTab(tab.dataset.settingsTab);
      if (tab.dataset.settingsTab === 'webhooks') loadWebhooks();
    });
    wireTablist(document.querySelector('.settings-tabs'), '[data-settings-tab]', (tab) => {
      selectSettingsTab(tab.dataset.settingsTab);
      if (tab.dataset.settingsTab === 'webhooks') loadWebhooks();
    });
    $('settings-save').addEventListener('click', handleSettingsSave);
    $('webhook-form').addEventListener('submit', (event) => {
      event.preventDefault();
      saveWebhook();
    });
    $('webhook-reset').addEventListener('click', resetWebhookForm);
    $('webhook-refresh').addEventListener('click', () => loadWebhooks());
    $('settings-resource-add').addEventListener('click', handleResourceAdd);
    $('settings-social-add').addEventListener('click', handleSocialAdd);
    $('settings-audio-add').addEventListener('click', handleAudioAdd);
    $('settings-resource-browse').addEventListener('click', openAssetsDialog);
    $('settings-open-console').addEventListener('click', () => {
      closeDialog('dialog-settings');
      openConsole();
    });
    $('settings-open-snmp-screen').addEventListener('click', () => {
      closeDialog('dialog-settings');
      location.hash = '#/live/snmp';
    });

    // Change Password (demo)
    $('password-form').addEventListener('submit', handlePasswordSubmit);

    // Console form
    $('command-presets').addEventListener('click', (event) => {
      const button = event.target.closest('button[data-command]');
      if (button) applyPreset(button.dataset.command);
    });
    $('console-form').addEventListener('submit', (event) => {
      event.preventDefault();
      runConsole(true);
    });
    $('console-command').addEventListener('input', () => {
      app.consoleTouched = true;
      updatePresetActive($('console-command').value.trim());
    });
    $('console-data').addEventListener('input', () => {
      app.consoleTouched = true;
    });

    document.addEventListener('visibilitychange', () => {
      if (!document.hidden && app.session) refreshAll();
    });
  }

  function init() {
    buildPresets();
    initLanguage();
    bindEvents();
    app.calendarMonth = new Date(new Date().getFullYear(), new Date().getMonth(), 1);
    app.session = loadSession();
    loadIdentity();
    refreshAuthInfo();
    verifyStoredSession();
    runConsole(false);
    const captionPath = /^\/live\/captions\/([^/]+)\/(\d+)\/?$/.exec(location.pathname || '');
    // Map the server-served caption route onto the SPA hash route whether or
    // not a session is restored yet, so an unauthenticated tab keeps the
    // intended route as pendingRoute and resumes there after demo sign-in.
    if (captionPath && !location.hash) {
      const target = `#\/live\/captions\/${captionPath[1]}\/${captionPath[2]}`;
      try { history.replaceState(null, '', target); } catch (_) { location.hash = target; }
    }
    applyRoute();
    setInterval(() => {
      if (app.session && !document.hidden) refreshAll();
    }, REFRESH_MS);
    if (app.session) refreshAll();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
