/* OpenCapture Stream — standalone HLS / MPEG-DASH preview pages.
 * Same-origin only: the manifest comes from ?stream=<same-origin path>.
 * Manifest parsing lives in /ui/preview-parse.js (OCPreviewParse), which covers
 * HLS variants + EXT-X-MEDIA alternate renditions/media segments and DASH MPDs
 * with BaseURL, SegmentTemplate/Timeline, SegmentList, SegmentBase, multi-Period
 * timelines, ContentProtection (DRM), XLink references and EventStream events.
 *
 * Playback selection:
 * - HLS: variant switching, alternate audio and subtitle rendition switching
 *   through the locally vendored hls.js player (/ui/vendor/hls.min.js) when
 *   MediaSource playback is available, the browser's native HLS support, or a
 *   parsed-details fallback.
 * - DASH: Representation selection for video/audio through the locally vendored
 *   dash.js player (/ui/vendor/dash.all.min.js) when available, native DASH
 *   playback, or a parsed-details fallback.
 * Both third-party players are served by this same-origin server and listed in
 * THIRD_PARTY_NOTICES.md with their license files.
 */
(() => {
  'use strict';

  const kind = document.body.dataset.previewKind === 'dash' ? 'dash' : 'hls';
  const parser = (typeof globalThis !== 'undefined' && globalThis.OCPreviewParse) || null;
  const video = document.getElementById(kind === 'dash' ? 'dash-player' : 'hls-player');
  const statusEl = document.getElementById('preview-status');
  const stateEl = document.getElementById('preview-state');
  const streamEl = document.getElementById('preview-stream');
  const fallbackEl = document.getElementById('preview-fallback');
  const manifestEl = document.getElementById('preview-manifest');
  const detailsWrap = document.getElementById('preview-details-wrap');
  const detailsEl = document.getElementById('preview-details');
  const segmentsWrap = document.getElementById('preview-segments-wrap');
  const segmentsTitle = document.getElementById('preview-segments-title');
  const segmentsEl = document.getElementById('preview-segments');
  const renditionsWrap = document.getElementById('preview-renditions');
  const renditionControls = document.getElementById('preview-rendition-controls');
  const renditionNote = document.getElementById('preview-rendition-note');
  const reloadBtn = document.getElementById('preview-reload');
  const openLink = document.getElementById('preview-open');
  const defaultFallback = fallbackEl ? fallbackEl.textContent : '';

  const config = kind === 'dash'
    ? {
        mime: 'application/dash+xml',
        marker: '<MPD',
        example: '?stream=/packages/<id>/manifest.mpd',
        label: 'MPEG-DASH',
      }
    : {
        mime: 'application/vnd.apple.mpegurl',
        marker: '#EXTM3U',
        example: '?stream=/packages/<id>/index.m3u8',
        label: 'HLS',
      };

  let activeHls = null;
  let activeDash = null;
  let parsedState = null;
  let streamState = '';
  let summaryState = '';

  function setStatus(text, tone) {
    if (!statusEl) return;
    statusEl.textContent = text;
    statusEl.className = `preview-status${tone ? ` is-${tone}` : ''}`;
  }

  function setState(text, tone) {
    if (!stateEl) return;
    stateEl.textContent = text;
    stateEl.className = `preview-pill${tone ? ` is-${tone}` : ''}`;
  }

  function setFallback(text) {
    if (!fallbackEl) return;
    fallbackEl.hidden = !text;
    fallbackEl.textContent = text || defaultFallback;
  }

  function setRenditionNote(text) {
    if (!renditionNote) return;
    renditionNote.textContent = text || '';
  }

  function safeStreamPath(raw) {
    const value = (raw || '').trim();
    if (!value) return '';
    if (!value.startsWith('/') || value.startsWith('//')) return '';
    if (/[\s\u0000-\u001f\u007f\\]/.test(value)) return '';
    if (value.includes('..')) return '';
    return value;
  }

  /** Resolve a manifest-relative reference against the current same-origin stream path. */
  function resolveSameOriginRef(baseStream, ref) {
    const raw = String(ref || '').trim();
    if (!raw) return '';
    if (/^[a-z][a-z0-9+.-]*:/i.test(raw) || raw.startsWith('//')) return '';
    const base = String(baseStream || '').split('?')[0].split('#')[0];
    const dir = base.slice(0, base.lastIndexOf('/') + 1);
    const combined = raw.startsWith('/') ? raw : `${dir}${raw}`;
    const parts = [];
    for (const piece of combined.split('/')) {
      if (!piece || piece === '.') continue;
      if (piece === '..') {
        if (!parts.length) return '';
        parts.pop();
      } else {
        parts.push(piece);
      }
    }
    return safeStreamPath(`/${parts.join('/')}`);
  }

  function nativeHlsSupported() {
    if (!video || typeof video.canPlayType !== 'function') return false;
    return video.canPlayType('application/vnd.apple.mpegurl') !== ''
      || video.canPlayType('application/x-mpegURL') !== '';
  }

  function nativeDashSupported() {
    if (!video || typeof video.canPlayType !== 'function') return false;
    return video.canPlayType('application/dash+xml') !== '';
  }

  function hlsJs() {
    const Hls = typeof globalThis !== 'undefined' ? globalThis.Hls : null;
    if (!Hls || typeof Hls.isSupported !== 'function' || !Hls.isSupported()) return null;
    return Hls;
  }

  function dashJs() {
    const dashjs = typeof globalThis !== 'undefined' ? globalThis.dashjs : null;
    if (!dashjs || !dashjs.MediaPlayer || typeof dashjs.MediaPlayer !== 'function') return null;
    return dashjs;
  }

  function formatDuration(seconds) {
    const total = Number(seconds);
    if (!Number.isFinite(total) || total <= 0) return '—';
    if (total >= 3600) {
      const hours = Math.floor(total / 3600);
      const minutes = Math.floor((total % 3600) / 60);
      const secs = Math.round(total % 60);
      return `${hours}h ${minutes}m ${secs}s`;
    }
    if (total >= 60) {
      const minutes = Math.floor(total / 60);
      const secs = Math.round(total % 60);
      return `${minutes}m ${secs}s`;
    }
    return `${Math.round(total * 10) / 10}s`;
  }

  function formatKbps(value) {
    const n = Number(value);
    if (!Number.isFinite(n) || n <= 0) return '';
    return `${Math.round(n / 1000)} kbps`;
  }

  function clearDetails() {
    if (detailsWrap) detailsWrap.hidden = true;
    if (detailsEl) detailsEl.replaceChildren();
    if (segmentsWrap) segmentsWrap.hidden = true;
    if (segmentsEl) segmentsEl.replaceChildren();
  }

  function renderDetails(rows) {
    if (!detailsEl) return;
    detailsEl.replaceChildren();
    rows.forEach(([label, value]) => {
      const dt = document.createElement('dt');
      dt.textContent = label;
      const dd = document.createElement('dd');
      dd.textContent = value;
      detailsEl.append(dt, dd);
    });
    if (detailsWrap) detailsWrap.hidden = rows.length === 0;
  }

  function renderSegments(title, items) {
    if (!segmentsEl) return;
    segmentsEl.replaceChildren();
    if (segmentsTitle) segmentsTitle.textContent = title;
    items.forEach((item) => {
      const li = document.createElement('li');
      const main = document.createElement('span');
      main.textContent = item.label;
      li.append(main);
      if (item.meta) {
        const small = document.createElement('small');
        small.textContent = item.meta;
        li.append(small);
      }
      segmentsEl.append(li);
    });
    if (segmentsWrap) segmentsWrap.hidden = items.length === 0;
  }

  function clearRenditionControls() {
    if (renditionControls) renditionControls.replaceChildren();
    if (renditionsWrap) renditionsWrap.hidden = true;
    setRenditionNote('');
  }

  function teardownPlayers() {
    if (activeHls) {
      try { activeHls.destroy(); } catch (_) { /* ignore */ }
      activeHls = null;
    }
    if (activeDash) {
      try { activeDash.reset(); } catch (_) { /* ignore */ }
      activeDash = null;
    }
    if (video) {
      try { if (typeof video.pause === 'function') video.pause(); } catch (_) { /* ignore */ }
      video.removeAttribute('src');
      try { if (typeof video.load === 'function') video.load(); } catch (_) { /* ignore */ }
    }
    document.querySelectorAll('track[data-oc-preview-track]').forEach((node) => node.remove());
    clearRenditionControls();
  }

  function addControl(labelText, select, hint) {
    if (!renditionControls) return;
    const field = document.createElement('label');
    field.className = 'preview-control';
    const label = document.createElement('span');
    label.textContent = labelText;
    field.append(label, select);
    if (hint) {
      const small = document.createElement('small');
      small.textContent = hint;
      field.append(small);
    }
    renditionControls.append(field);
  }

  function makeSelect(options, value, onChange, ariaLabel) {
    const select = document.createElement('select');
    select.setAttribute('aria-label', ariaLabel || 'Playback selection');
    options.forEach((option) => {
      const node = document.createElement('option');
      node.value = String(option.value);
      node.textContent = option.label;
      select.append(node);
    });
    select.value = String(value);
    select.addEventListener('change', () => onChange(select.value, select));
    return select;
  }

  function showRenditionControls() {
    if (renditionsWrap) renditionsWrap.hidden = false;
  }

  /* ---------------- HLS summaries & switching ---------------- */

  function summarizeHls(parsed) {
    const media = Array.isArray(parsed.media) ? parsed.media : [];
    if (parsed.manifestType === 'master') {
      const rows = [
        ['Manifest type', 'Master playlist (#EXT-X-STREAM-INF)'],
        ['Variant streams', String(parsed.variants.length)],
        ['Alternate renditions', String(media.length)],
      ];
      if (media.length) {
        rows.push(['Rendition types', Array.from(new Set(media.map((m) => m.type || 'unknown'))).join(', ')]);
      }
      renderDetails(rows);
      const items = parsed.variants.slice(0, 24).map((variant) => ({
        label: `${variant.iFrameOnly ? '[I-frame] ' : ''}${variant.name || 'variant'} → ${variant.url || '—'}`,
        meta: [
          variant.resolution || 'resolution —',
          formatKbps(variant.bandwidth),
          variant.codecs || '',
          variant.frameRate ? `${variant.frameRate} fps` : '',
        ].filter(Boolean).join(' · '),
      }));
      media.slice(0, 24).forEach((entry) => {
        const flags = [];
        if (entry.isDefault) flags.push('default');
        if (entry.autoSelect) flags.push('auto-select');
        if (entry.forced) flags.push('forced');
        if (entry.instreamId) flags.push(entry.instreamId);
        items.push({
          label: `[${entry.type || 'MEDIA'}] ${entry.name || entry.groupId || 'rendition'} → ${entry.uri || 'embedded (no URI)'}`,
          meta: [
            entry.groupId ? `group ${entry.groupId}` : '',
            entry.language || '',
            entry.characteristics || '',
            flags.join(', '),
          ].filter(Boolean).join(' · '),
        });
      });
      renderSegments('Variant streams / alternate renditions', items);
      return `${parsed.variants.length} variant${parsed.variants.length === 1 ? '' : 's'}${media.length ? `, ${media.length} alternate rendition${media.length === 1 ? '' : 's'}` : ''}`;
    }
    const rows = [
      ['Manifest type', parsed.endList ? 'VOD media playlist (#EXT-X-ENDLIST)' : (parsed.playlistType === 'EVENT' ? 'Event media playlist' : 'Live media playlist')],
      ['Segments', String(parsed.segments.length)],
      ['Total duration', formatDuration(parsed.totalDuration)],
      ['Target duration', parsed.targetDuration ? `${parsed.targetDuration}s` : '—'],
      ['Encryption', parsed.encrypted ? 'encrypted (#EXT-X-KEY)' : 'none / clear'],
    ];
    if (parsed.playlistType) rows.splice(1, 0, ['Playlist type', parsed.playlistType]);
    renderDetails(rows);
    const items = parsed.segments.slice(0, 24).map((segment, index) => ({
      label: `#${index + 1} ${segment.url}`,
      meta: segment.duration ? formatDuration(segment.duration) : '',
    }));
    renderSegments('Segments', items);
    return `${parsed.segments.length} segment${parsed.segments.length === 1 ? '' : 's'}, ${formatDuration(parsed.totalDuration)}`;
  }

  function hlsVariantLabel(variant, index) {
    const parts = [variant.name || `Variant ${index + 1}`];
    if (variant.resolution) parts.push(variant.resolution);
    else if (variant.width && variant.height) parts.push(`${variant.width}x${variant.height}`);
    const kbps = formatKbps(variant.bandwidth);
    if (kbps) parts.push(kbps);
    if (variant.codecs) parts.push(variant.codecs);
    return parts.join(' · ');
  }

  function buildNativeHlsControls(parsed) {
    if (!renditionControls) return;
    renditionControls.replaceChildren();
    const variants = parsed.variants.filter((variant) => !variant.iFrameOnly && variant.url);
    const audio = parsed.media.filter((entry) => entry.type === 'AUDIO');
    const subtitles = parsed.media.filter((entry) => entry.type === 'SUBTITLES');
    const captions = parsed.media.filter((entry) => entry.type === 'CLOSED-CAPTIONS');
    let variantSelect = null;
    let audioSelect = null;
    let subtitleSelect = null;
    const describe = () => {
      const bits = [];
      const variant = variants[Number(variantSelect ? variantSelect.value : 0)] || variants[0];
      if (variant) bits.push(`variant ${hlsVariantLabel(variant, Number(variantSelect ? variantSelect.value : 0))} → ${resolveSameOriginRef(streamState, variant.url) || variant.url}`);
      if (audioSelect && audioSelect.value !== '') {
        const entry = audio[Number(audioSelect.value)];
        if (entry) bits.push(`audio ${entry.name || entry.language || entry.groupId} → ${entry.uri ? (resolveSameOriginRef(streamState, entry.uri) || entry.uri) : 'embedded'}`);
      }
      if (subtitleSelect && subtitleSelect.value !== '-1') {
        const entry = subtitles[Number(subtitleSelect.value)];
        if (entry) bits.push(`subtitles ${entry.name || entry.language || entry.groupId} → ${entry.uri ? (resolveSameOriginRef(streamState, entry.uri) || entry.uri) : 'embedded'}`);
      }
      if (captions.length) {
        bits.push(`closed captions: ${captions.map((entry) => entry.name || entry.instreamId || 'embedded').join(', ')}`);
      }
      setRenditionNote(bits.join(' · '));
    };
    const applySubtitleTrack = () => {
      if (!video) return;
      document.querySelectorAll('track[data-oc-preview-track]').forEach((node) => node.remove());
      if (!subtitleSelect || subtitleSelect.value === '-1') return;
      const entry = subtitles[Number(subtitleSelect.value)];
      if (!entry) return;
      const src = entry.uri ? resolveSameOriginRef(streamState, entry.uri) : '';
      if (!src) {
        setRenditionNote(`Subtitle rendition ${entry.name || ''} has no same-origin WebVTT playlist URI.`);
        return;
      }
      const track = document.createElement('track');
      track.kind = 'subtitles';
      track.label = entry.name || entry.language || 'Subtitles';
      if (entry.language) track.srclang = entry.language;
      if (entry.isDefault) track.default = true;
      track.src = src;
      track.dataset.ocPreviewTrack = 'subtitle';
      video.append(track);
    };
    const applyVariant = (attemptPlay) => {
      if (!video) return;
      const variant = variants[Number(variantSelect ? variantSelect.value : 0)] || variants[0];
      if (!variant) return;
      const url = resolveSameOriginRef(streamState, variant.url);
      if (!url) {
        setRenditionNote('Selected variant URL is not a same-origin path.');
        return;
      }
      const changed = video.getAttribute('src') !== url;
      if (changed) video.src = url;
      applySubtitleTrack();
      if (attemptPlay && typeof video.play === 'function') {
        const attempt = video.play();
        if (attempt && typeof attempt.catch === 'function') attempt.catch(() => {});
      }
      describe();
    };
    if (variants.length) {
      variantSelect = makeSelect(
        variants.map((variant, index) => ({ value: index, label: hlsVariantLabel(variant, index) })),
        variants.findIndex((variant) => variant.name) >= 0 ? 0 : 0,
        () => applyVariant(true),
        'HLS variant stream',
      );
      addControl('Variant stream', variantSelect, `${variants.length} variant playlist${variants.length === 1 ? '' : 's'}`);
    }
    if (audio.length) {
      audioSelect = makeSelect(
        [{ value: '', label: 'Manifest default' }].concat(audio.map((entry, index) => ({
          value: index,
          label: `${entry.name || `Audio ${index + 1}`}${entry.language ? ` (${entry.language})` : ''}${entry.isDefault ? ' · default' : ''}`,
        }))),
        '',
        () => {
          const entry = audio[Number(audioSelect.value)];
          if (entry && entry.uri && video && video.audioTracks && video.audioTracks.length) {
            for (let i = 0; i < video.audioTracks.length; i += 1) {
              const track = video.audioTracks[i];
              const match = (entry.language && track.language === entry.language)
                || (entry.name && (track.label === entry.name || track.language === entry.name));
              if (match) track.enabled = true;
            }
          }
          describe();
        },
        'HLS alternate audio rendition',
      );
      addControl('Alternate audio', audioSelect, 'Switches the alternate audio rendition where the browser exposes audio tracks.');
    }
    if (subtitles.length) {
      subtitleSelect = makeSelect(
        [{ value: -1, label: 'Off' }].concat(subtitles.map((entry, index) => ({
          value: index,
          label: `${entry.name || `Subtitles ${index + 1}`}${entry.language ? ` (${entry.language})` : ''}${entry.forced ? ' · forced' : ''}`,
        }))),
        subtitles.findIndex((entry) => entry.isDefault) >= 0 ? subtitles.findIndex((entry) => entry.isDefault) : -1,
        () => applyVariant(false),
        'HLS subtitles rendition',
      );
      addControl('Subtitles', subtitleSelect, 'Attaches the selected same-origin subtitle playlist as a video text track.');
    }
    if (captions.length) {
      const note = document.createElement('p');
      note.className = 'preview-note';
      note.textContent = `Embedded closed captions: ${captions.map((entry) => `${entry.name || entry.instreamId || 'CC'}${entry.instreamId ? ` (${entry.instreamId})` : ''}`).join(', ')}.`;
      renditionControls.append(note);
    }
    showRenditionControls();
    describe();
    return { applyVariant, hasVariants: variants.length > 0 };
  }

  function setupHlsJsMaster(Hls, parsed) {
    if (!video) return false;
    try {
      const hls = new Hls({ enableWorker: true, lowLatencyMode: false });
      activeHls = hls;
      let parsedOnce = false;
      hls.on(Hls.Events.ERROR, (_event, data) => {
        if (data && data.fatal) {
          setStatus(`hls.js playback error (${data.type || 'fatal'}${data.details ? `: ${data.details}` : ''}). Manifest details from the parser remain below.`, 'bad');
          setState('playback error', 'bad');
          setFallback('hls.js could not play this manifest (segments may be placeholders or use unsupported codecs). The parsed details and stream listings remain available.');
        }
      });
      hls.on(Hls.Events.MANIFEST_PARSED, () => {
        if (parsedOnce || activeHls !== hls) return;
        parsedOnce = true;
        if (!renditionControls) return;
        renditionControls.replaceChildren();
        const levels = Array.isArray(hls.levels) ? hls.levels : [];
        const audioTracks = Array.isArray(hls.audioTracks) ? hls.audioTracks : [];
        const subtitleTracks = Array.isArray(hls.subtitleTracks) ? hls.subtitleTracks : [];
        const describe = () => {
          const bits = [];
          if (hls.currentLevel >= 0 && levels[hls.currentLevel]) {
            const level = levels[hls.currentLevel];
            bits.push(`hls.js level ${hls.currentLevel}${level.width && level.height ? ` (${level.width}x${level.height})` : ''}${level.bitrate ? ` · ${Math.round(level.bitrate / 1000)} kbps` : ''}`);
          } else {
            bits.push('hls.js automatic bitrate (ABR)');
          }
          if (audioTracks.length) {
            const track = audioTracks[hls.audioTrack];
            bits.push(`audio ${track ? (track.name || track.lang || `track ${hls.audioTrack}`) : 'auto'}`);
          }
          if (subtitleTracks.length) {
            const track = hls.subtitleTrack >= 0 ? subtitleTracks[hls.subtitleTrack] : null;
            bits.push(`subtitles ${track ? (track.name || track.lang || `track ${hls.subtitleTrack}`) : 'off'}`);
          }
          setRenditionNote(bits.join(' · '));
        };
        if (levels.length) {
          const levelSelect = makeSelect(
            [{ value: -1, label: 'Auto (ABR)' }].concat(levels.map((level, index) => ({
              value: index,
              label: `${level.name || `Level ${index + 1}`}${level.width && level.height ? ` · ${level.width}x${level.height}` : ''}${level.bitrate ? ` · ${Math.round(level.bitrate / 1000)} kbps` : ''}`,
            }))),
            hls.currentLevel >= 0 ? hls.currentLevel : -1,
            (value) => {
              const index = Number(value);
              if (index < 0) {
                hls.currentLevel = -1;
                hls.loadLevel = -1;
                hls.nextLevel = -1;
              } else if (Number.isInteger(index) && index < levels.length) {
                hls.currentLevel = index;
              }
              describe();
            },
            'HLS variant stream',
          );
          addControl('Variant stream', levelSelect, `${levels.length} parsed level${levels.length === 1 ? '' : 's'} in the master playlist`);
        }
        if (audioTracks.length) {
          const audioSelect = makeSelect(
            audioTracks.map((track, index) => ({
              value: index,
              label: `${track.name || track.lang || `Audio ${index + 1}`}${track.lang ? ` (${track.lang})` : ''}${track.groupId ? ` · ${track.groupId}` : ''}`,
            })),
            Math.max(0, hls.audioTrack),
            (value) => {
              const index = Number(value);
              if (Number.isInteger(index) && index >= 0 && index < audioTracks.length) hls.audioTrack = index;
              describe();
            },
            'HLS alternate audio rendition',
          );
          addControl('Alternate audio', audioSelect, `${audioTracks.length} alternate audio rendition${audioTracks.length === 1 ? '' : 's'}`);
        }
        if (subtitleTracks.length) {
          const defaultSubtitle = hls.subtitleTrack >= 0 ? hls.subtitleTrack : -1;
          const subtitleSelect = makeSelect(
            [{ value: -1, label: 'Off' }].concat(subtitleTracks.map((track, index) => ({
              value: index,
              label: `${track.name || track.lang || `Subtitles ${index + 1}`}${track.lang ? ` (${track.lang})` : ''}${track.forced ? ' · forced' : ''}`,
            }))),
            defaultSubtitle,
            (value) => {
              const index = Number(value);
              if (Number.isInteger(index) && index >= -1 && index < subtitleTracks.length) {
                hls.subtitleTrack = index;
                hls.subtitleDisplay = index >= 0;
              }
              describe();
            },
            'HLS subtitles rendition',
          );
          addControl('Subtitles', subtitleSelect, `${subtitleTracks.length} subtitle rendition${subtitleTracks.length === 1 ? '' : 's'}`);
        }
        showRenditionControls();
        describe();
        const attempt = video.play();
        if (attempt && typeof attempt.catch === 'function') attempt.catch(() => {});
        setStatus(`HLS master playlist loaded into the local hls.js player (${summaryState}).`, 'ok');
        setState('playable', 'ok');
        setFallback('If playback does not start, pick a variant or press play on the video element; hls.js and the caption/rendition selectors switch renditions without leaving this page.');
      });
      hls.loadSource(streamState);
      hls.attachMedia(video);
      return true;
    } catch (_) {
      if (activeHls) {
        try { activeHls.destroy(); } catch (__) { /* ignore */ }
      }
      activeHls = null;
      return false;
    }
  }

  /* ---------------- DASH summaries & representation selection ---------------- */

  function summarizeDash(parsed) {
    const drm = Array.isArray(parsed.drm) ? parsed.drm : [];
    const drmSchemes = Array.from(new Set(drm.map((entry) => entry.schemeIdUri)));
    const periods = Array.isArray(parsed.periods) ? parsed.periods : [];
    const xlinks = Array.isArray(parsed.xlinks) ? parsed.xlinks : [];
    const eventStreams = Array.isArray(parsed.eventStreams) ? parsed.eventStreams : [];
    const rows = [
      ['Manifest type', parsed.type === 'dynamic' ? 'dynamic (live)' : (parsed.type || 'static')],
      ['Duration', parsed.duration || '—'],
      ['Min buffer time', parsed.minBufferTime || '—'],
      ['Periods', String(periods.length)],
      ['Representations', String(parsed.representations.length)],
      ['Profiles', parsed.profiles || '—'],
      ['DRM / ContentProtection', drm.length ? `detected: ${drm.length} element${drm.length === 1 ? '' : 's'} (${drmSchemes.join(', ')}${drm.some((d) => d.keyId) ? '; default_KID present' : ''})` : 'none detected'],
    ];
    if (parsed.baseUrls && parsed.baseUrls.length) {
      rows.push(['MPD BaseURL', parsed.baseUrls.slice(0, 2).join(' , ')]);
    }
    if (xlinks.length) {
      const hrefs = xlinks.slice(0, 3).map((entry) => `${entry.element}: ${entry.href}`).join(' , ');
      rows.push(['XLink references', `${xlinks.length} reference${xlinks.length === 1 ? '' : 's'} (${hrefs})`]);
    }
    if (eventStreams.length) {
      const eventCount = eventStreams.reduce((total, stream) => total + stream.events.length, 0);
      const schemes = Array.from(new Set(eventStreams.map((stream) => stream.schemeIdUri || '(no scheme)'))).slice(0, 3);
      rows.push(['EventStreams', `${eventStreams.length} stream${eventStreams.length === 1 ? '' : 's'} (${schemes.join(', ')}) · ${eventCount} event${eventCount === 1 ? '' : 's'}`]);
    }
    const periodList = periods.map((period) => `${period.id}${period.start ? '@' + period.start : ''}${period.remote ? ' [xlink]' : ''}${period.representations ? ` (${period.representations} rep${period.representations === 1 ? '' : 's'})` : ''}`);
    if (periodList.length) rows.push(['Period timeline', periodList.join(' → ').slice(0, 240)]);
    if (parsed.segmentLists && parsed.segmentLists.length) {
      rows.push(['SegmentList', `${parsed.segmentLists.length} list${parsed.segmentLists.length === 1 ? '' : 's'} (${parsed.segmentLists[0].count} SegmentURL, duration ${parsed.segmentLists[0].duration || '—'}/${parsed.segmentLists[0].timescale || '1'})`]);
    }
    if (parsed.segmentBases && parsed.segmentBases.length) {
      rows.push(['SegmentBase', `${parsed.segmentBases.length} base${parsed.segmentBases.length === 1 ? '' : 's'} (indexRange ${parsed.segmentBases[0].indexRange || '—'}, init ${parsed.segmentBases[0].initialization || '—'})`]);
    }
    renderDetails(rows);
    let items = parsed.segments.slice(0, 30).map((segment, index) => ({
      label: `#${index + 1} [${segment.periodId} · ${segment.representationId}] ${segment.url}`,
      meta: segment.kind === 'init' ? 'initialization' : (segment.kind === 'base' ? 'base resource' : 'media segment'),
    }));
    if (items.length === 0) {
      items = parsed.representations.slice(0, 24).map((rep) => ({
        label: `Representation ${rep.id}${rep.bandwidth ? ` · ${Math.round(Number(rep.bandwidth) / 1000)} kbps` : ''} [period ${rep.periodId}]`,
        meta: [
          rep.codecs || '',
          rep.width && rep.height ? `${rep.width}x${rep.height}` : '',
          rep.mimeType || rep.contentType || '',
          rep.xlinkHref ? `xlink ${rep.xlinkHref}` : '',
          rep.segmentKind === 'template' && !rep.segmentCount ? 'template without media timeline' : rep.template || (rep.segmentKind !== 'none' ? rep.segmentKind : ''),
        ].filter(Boolean).join(' · '),
      }));
    }
    if (items.length === 0 && periods.length) {
      items = periods.map((period) => ({
        label: `Period ${period.id} · start ${period.start || '—'}`,
        meta: `duration ${period.duration || '—'} · ${period.representations} representation(s)${period.xlinkHref ? ` · xlink ${period.xlinkHref}` : ''}`,
      }));
    }
    const eventItems = [];
    eventStreams.forEach((stream) => {
      stream.events.slice(0, 12).forEach((event, index) => {
        eventItems.push({
          label: `[${stream.schemeIdUri || 'event'}${event.id ? ` #${event.id}` : ''}] ${event.messageData || '(no messageData)'}`,
          meta: `period ${stream.periodId} · t+${Number(event.presentationTimeMs) || 0} ms${event.duration !== '' ? ` · duration ${event.duration}` : ''}`,
        });
      });
      if (stream.xlinkHref) {
        eventItems.push({
          label: `[EventStream xlink] ${stream.xlinkHref}`,
          meta: `period ${stream.periodId} · scheme ${stream.schemeIdUri || '—'}`,
        });
      }
    });
    renderSegments('Representations / segments / events', items.concat(eventItems).slice(0, 36));
    const segmentText = parsed.segments.length > 0 ? `, ${parsed.segments.length} segment sample${parsed.segments.length === 1 ? '' : 's'}` : '';
    const drmText = drm.length > 0 ? `, DRM detected (${drmSchemes.length} scheme${drmSchemes.length === 1 ? '' : 's'})` : '';
    const xlinkText = xlinks.length > 0 ? `, ${xlinks.length} XLink reference${xlinks.length === 1 ? '' : 's'}` : '';
    return `${parsed.representations.length} representation${parsed.representations.length === 1 ? '' : 's'} across ${periods.length} period${periods.length === 1 ? '' : 's'}${segmentText}${xlinkText}${drmText}`;
  }

  function dashRepLabel(rep) {
    const parts = [`Representation ${rep.id}`];
    if (rep.width && rep.height) parts.push(`${rep.width}x${rep.height}`);
    if (rep.bandwidth) parts.push(`${Math.round(Number(rep.bandwidth) / 1000)} kbps`);
    if (rep.codecs) parts.push(rep.codecs);
    if (rep.periodId) parts.push(`period ${rep.periodId}`);
    return parts.join(' · ');
  }

  function isVideoRep(rep) {
    if (rep.contentType === 'video' || /^video\//.test(rep.mimeType || '')) return true;
    if (rep.width || rep.height) return true;
    return false;
  }

  function isAudioRep(rep) {
    if (rep.contentType === 'audio' || /^audio\//.test(rep.mimeType || '')) return true;
    if (rep.audioSamplingRate) return true;
    return false;
  }

  function setupDashControls(parsed, dashPlayer) {
    if (!renditionControls) return;
    renditionControls.replaceChildren();
    const reps = Array.isArray(parsed.representations) ? parsed.representations : [];
    const videoReps = reps.filter((rep) => isVideoRep(rep) && !isAudioRep(rep));
    const audioReps = reps.filter((rep) => isAudioRep(rep) && !isVideoRep(rep));
    const describe = () => {
      const bits = [];
      const vIndex = videoReps.findIndex((rep) => rep.id === dashSelection.videoId && rep.periodId === dashSelection.videoPeriod);
      if (vIndex >= 0) bits.push(`video ${dashRepLabel(videoReps[vIndex])} · ${(videoReps[vIndex].urls || [])[0] || 'no segment URL in manifest'}`);
      if (audioReps.length) {
        const aIndex = audioReps.findIndex((rep) => rep.id === dashSelection.audioId && rep.periodId === dashSelection.audioPeriod);
        if (aIndex >= 0) bits.push(`audio ${dashRepLabel(audioReps[aIndex])}`);
      }
      setRenditionNote(bits.join(' · '));
    };
    const pin = (type, rep) => {
      if (!dashPlayer || !rep) return;
      const list = type === 'video' ? videoReps : audioReps;
      const index = list.findIndex((item) => item.id === rep.id && item.periodId === rep.periodId);
      try {
        if (typeof dashPlayer.setRepresentationForTypeById === 'function') {
          dashPlayer.setRepresentationForTypeById(type, rep.id, true);
        } else if (typeof dashPlayer.setRepresentationForTypeByIndex === 'function' && index >= 0) {
          dashPlayer.setRepresentationForTypeByIndex(type, index, true);
        }
      } catch (_) {
        setRenditionNote(`Representation ${rep.id} selected; the dash.js player rejected the switch.`);
      }
    };
    if (videoReps.length) {
      const initial = videoReps[0];
      dashSelection.videoId = initial.id;
      dashSelection.videoPeriod = initial.periodId;
      const select = makeSelect(
        videoReps.map((rep) => ({ value: `${rep.periodId}::${rep.id}`, label: dashRepLabel(rep) })),
        `${initial.periodId}::${initial.id}`,
        (value) => {
          const rep = videoReps.find((item) => `${item.periodId}::${item.id}` === value);
          if (!rep) return;
          dashSelection.videoId = rep.id;
          dashSelection.videoPeriod = rep.periodId;
          pin('video', rep);
          describe();
        },
        'DASH video representation',
      );
      addControl('Video Representation', select, `${videoReps.length} video representation${videoReps.length === 1 ? '' : 's'}`);
    }
    if (audioReps.length) {
      const initial = audioReps[0];
      dashSelection.audioId = initial.id;
      dashSelection.audioPeriod = initial.periodId;
      const select = makeSelect(
        audioReps.map((rep) => ({ value: `${rep.periodId}::${rep.id}`, label: dashRepLabel(rep) })),
        `${initial.periodId}::${initial.id}`,
        (value) => {
          const rep = audioReps.find((item) => `${item.periodId}::${item.id}` === value);
          if (!rep) return;
          dashSelection.audioId = rep.id;
          dashSelection.audioPeriod = rep.periodId;
          pin('audio', rep);
          describe();
        },
        'DASH audio representation',
      );
      addControl('Audio Representation', select, `${audioReps.length} audio representation${audioReps.length === 1 ? '' : 's'}`);
    }
    showRenditionControls();
    describe();
  }

  const dashSelection = { videoId: '', videoPeriod: '', audioId: '', audioPeriod: '' };

  function setupDashJsMaster(dashjs, parsed) {
    if (!video) return false;
    try {
      const player = dashjs.MediaPlayer().create();
      activeDash = player;
      try {
        if (typeof player.updateSettings === 'function') {
          player.updateSettings({
            streaming: { abr: { autoSwitchBitrate: { video: false, audio: false } } },
          });
        }
      } catch (_) { /* settings API differences are non-fatal */ }
      try {
        if (typeof player.on === 'function') {
          player.on('playbackError', () => {
            setStatus(`dash.js playback error while loading ${streamState}. The manifest details remain below.`, 'bad');
            setState('playback error', 'bad');
            setFallback('dash.js could not play this manifest (segments may be placeholders or use unsupported codecs). The parsed details and segment listings remain available.');
          });
        }
      } catch (_) { /* optional event API */ }
      player.initialize(video, streamState, false);
      setupDashControls(parsed, player);
      const attempt = video.play();
      if (attempt && typeof attempt.catch === 'function') attempt.catch(() => {});
      setStatus(`MPEG-DASH manifest loaded into the local dash.js player (${summaryState}).`, 'ok');
      setState('playable', 'ok');
      setFallback('If playback does not start, pick a Video/Audio Representation or press play on the video element; dash.js is served locally from /ui/vendor/dash.all.min.js.');
      return true;
    } catch (_) {
      if (activeDash) {
        try { activeDash.reset(); } catch (__) { /* ignore */ }
      }
      activeDash = null;
      return false;
    }
  }

  async function load() {
    const params = new URLSearchParams(location.search);
    const raw = params.get('stream') || '';
    teardownPlayers();
    parsedState = null;
    streamState = '';
    summaryState = '';
    if (manifestEl) {
      manifestEl.hidden = true;
      manifestEl.textContent = '';
    }
    if (openLink) openLink.hidden = true;
    clearDetails();

    if (!raw.trim()) {
      if (streamEl) streamEl.textContent = '—';
      setStatus(`No ?stream= parameter given. Append ${config.example}.`, 'bad');
      setState('no stream', 'bad');
      setFallback(defaultFallback);
      return;
    }
    const stream = safeStreamPath(raw);
    if (!stream) {
      if (streamEl) streamEl.textContent = raw;
      setStatus('Rejected stream: only same-origin paths starting with "/" are allowed.', 'bad');
      setState('rejected', 'bad');
      setFallback('The preview page only loads same-origin manifests (for example /packages/1/index.m3u8). External URLs are not requested.');
      return;
    }
    if (!parser) {
      setStatus('Manifest parser script (/ui/preview-parse.js) is not loaded.', 'bad');
      setState('parser missing', 'bad');
      setFallback('The shared manifest parser /ui/preview-parse.js could not be loaded from this same-origin server.');
      return;
    }
    streamState = stream;
    if (streamEl) streamEl.textContent = stream;
    if (openLink) {
      openLink.href = stream;
      openLink.hidden = false;
    }
    setStatus(`Loading ${config.label} manifest ${stream}…`, '');
    setState('loading', '');

    let manifestText = '';
    try {
      const response = await fetch(stream, { cache: 'no-store' });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      manifestText = await response.text();
    } catch (err) {
      setStatus(`Manifest fetch failed: ${err.message || err}`, 'bad');
      setState('unavailable', 'bad');
      setFallback(`Could not load ${stream}. Materialize the package or start the channel first, or check the ?stream= path.`);
      return;
    }
    if (streamState !== stream) return;

    if (manifestEl) {
      manifestEl.hidden = false;
      manifestEl.textContent = manifestText.length > 6000 ? `${manifestText.slice(0, 6000)}\n…` : manifestText;
    }
    if (!manifestText.includes(config.marker)) {
      setStatus(`Fetched ${stream}, but it does not look like a ${config.label} manifest (missing ${config.marker}).`, 'bad');
      setState('unexpected format', 'bad');
      setFallback(`The fetched document is not a ${config.label} manifest. A ${config.label} manifest must contain ${config.marker}.`);
      return;
    }

    const parsed = kind === 'dash' ? parser.parseDash(manifestText) : parser.parseHls(manifestText);
    let summary = '';
    let hasPlayableStructure = false;
    if (kind === 'dash') {
      if (parsed.error) {
        setStatus(`Fetched ${stream}, but the MPD could not be parsed: ${parsed.error}.`, 'bad');
        setState('parse error', 'bad');
        setFallback('The DASH manifest was fetched but could not be parsed as XML MPD. The raw manifest text is shown below.');
        return;
      }
      hasPlayableStructure = parsed.representations.length > 0 || parsed.periods.length > 0;
      summary = summarizeDash(parsed);
    } else {
      hasPlayableStructure = parsed.manifestType === 'master'
        ? (parsed.variants.length > 0 || (parsed.media || []).some((m) => m.uri))
        : parsed.segments.length > 0;
      summary = summarizeHls(parsed);
    }
    parsedState = parsed;
    summaryState = summary;

    if (!hasPlayableStructure) {
      setStatus(`Manifest fetched (${manifestText.length} bytes) and parsed, but no ${kind === 'dash' ? 'representations or periods' : 'segments or variant streams'} were found (${summary}).`, 'bad');
      setState('parsed · empty', 'bad');
      setFallback(`The ${config.label} manifest was fetched but contains no media segments or variant streams. It may be an incomplete or placeholder manifest — the manifest text and parsed details are shown below.`);
      return;
    }

    if (!video) {
      setStatus(`Manifest fetched and parsed (${summary}), but the video element is missing.`, 'bad');
      setState('parsed', '');
      return;
    }

    if (kind === 'dash') {
      const dashjs = dashJs();
      if (dashjs && setupDashJsMaster(dashjs, parsed)) {
        return;
      }
      setupDashControls(parsed, null);
      if (nativeDashSupported()) {
        video.addEventListener('error', () => {
          setStatus(`Playback error while loading ${stream}. The manifest was fetched and parsed (${summary}); segments may be placeholders or use codecs this browser cannot decode.`, 'bad');
          setState('playback error', 'bad');
        }, { once: true });
        video.src = stream;
        try { await video.play(); } catch (_) { /* autoplay may be blocked */ }
        setStatus(`MPEG-DASH manifest loaded into the native player (${summary}).`, 'ok');
        setState('playable', 'ok');
        setFallback('Representation switching needs the local dash.js player; native playback uses the manifest adaptively. The Representation selectors above report the selected video/audio tier.');
        return;
      }
      setStatus(`Manifest fetched and parsed: ${summary}. In-browser DASH playback is unavailable (the local dash.js player could not be loaded or is unsupported here); parsed details and Representation selectors are shown below.`, 'ok');
      setState('manifest parsed', 'ok');
      setFallback(`This browser cannot play MPEG-DASH natively and the local dash.js player could not be started. The manifest was fetched and parsed (${summary}); use the Representation selectors, details, segment list and raw manifest below to inspect every tier.`);
      return;
    }

    // HLS
    if (parsed.manifestType === 'master') {
      const Hls = hlsJs();
      if (Hls && setupHlsJsMaster(Hls, parsed)) {
        return;
      }
      const controls = buildNativeHlsControls(parsed);
      if (nativeHlsSupported()) {
        video.addEventListener('error', () => {
          setStatus(`Playback error while loading ${stream}. The manifest was fetched and parsed (${summary}); segments may be placeholders or use codecs this browser cannot decode.`, 'bad');
          setState('playback error', 'bad');
        }, { once: true });
        controls.applyVariant(true);
        setStatus(`HLS master playlist loaded into the native player (${summary}); use the Variant stream, Alternate audio and Subtitles selectors to switch renditions.`, 'ok');
        setState('playable', 'ok');
        setFallback('If playback does not start, confirm the selected variant playlist and segments exist below and press play on the video element.');
        return;
      }
      setStatus(`Manifest fetched and parsed: ${summary}. In-browser HLS playback is unavailable (local hls.js is not supported here and native HLS is absent); parsed details and rendition selectors are shown below.`, 'ok');
      setState('manifest parsed', 'ok');
      setFallback(`This browser cannot play HLS natively and hls.js is not supported here. The manifest was fetched and parsed (${summary}); the Variant stream, Alternate audio and Subtitles selectors resolve the same-origin playlist URLs below, with the parsed details and raw manifest.`);
      return;
    }

    // HLS media playlist
    const Hls = hlsJs();
    if (Hls) {
      try {
        const hls = new Hls({ enableWorker: true });
        activeHls = hls;
        let loaded = false;
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (data && data.fatal) {
            setStatus(`hls.js playback error while loading ${stream} (${summary}).`, 'bad');
            setState('playback error', 'bad');
          }
        });
        hls.on(Hls.Events.MANIFEST_PARSED, () => {
          if (loaded) return;
          loaded = true;
          const attempt = video.play();
          if (attempt && typeof attempt.catch === 'function') attempt.catch(() => {});
          setStatus(`HLS media playlist loaded into the local hls.js player (${summary}).`, 'ok');
          setState('playable', 'ok');
          setFallback('If playback does not start, confirm the segments listed below exist and press play on the video element.');
        });
        hls.loadSource(stream);
        hls.attachMedia(video);
        return;
      } catch (_) {
        if (activeHls) {
          try { activeHls.destroy(); } catch (__) { /* ignore */ }
        }
        activeHls = null;
      }
    }
    if (!nativeHlsSupported()) {
      setStatus(`Manifest fetched and parsed: ${summary}. Native HLS playback is not available in this browser; details and the segment list are shown below.`, 'ok');
      setState('manifest parsed', 'ok');
      setFallback(`This browser cannot play HLS natively. The manifest was fetched and parsed (${summary}); the details, segment list and raw manifest are shown below.`);
      return;
    }
    video.addEventListener('error', () => {
      setStatus(`Playback error while loading ${stream}. The manifest was fetched and parsed (${summary}); segments may be placeholders or use codecs this browser cannot decode.`, 'bad');
      setState('playback error', 'bad');
    }, { once: true });
    video.src = stream;
    try {
      await video.play();
    } catch (_) {
      // Autoplay may be blocked; the controls remain usable.
    }
    setStatus(`HLS manifest loaded into the native player (${summary}).`, 'ok');
    setState('playable', 'ok');
    setFallback('If playback does not start, confirm the segments listed below exist and press play on the video element.');
  }

  if (reloadBtn) reloadBtn.addEventListener('click', load);
  load();
})();
