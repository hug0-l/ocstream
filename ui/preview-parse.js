/* OpenCapture Stream — shared standalone-preview manifest parsers.
 * Pure JavaScript (browser global + Node module export), no external libraries.
 * Exposes globalThis.OCPreviewParse = { parseHls, parseDash, parseAttributeList }.
 *
 * HLS parsing covers master playlists (#EXT-X-STREAM-INF), alternate renditions
 * (#EXT-X-MEDIA), media playlists (segments/durations, VOD/live, target
 * duration, encryption) and playlist type.
 *
 * DASH parsing uses an internal lightweight XML reader (no DOMParser needed):
 * MPD/Period/AdaptationSet/Representation attributes, BaseURL chains,
 * SegmentTemplate (duration/timescale, startNumber, SegmentTimeline, $Number$,
 * $Time$, $RepresentationID$, $Bandwidth$), SegmentList/SegmentURL,
 * SegmentBase/Initialization ranges, multi-Period timelines, generic
 * ContentProtection (DRM) detection, XLink references (`xlink:href` on
 * Period/AdaptationSet/Representation/EventStream/segment containers) and
 * EventStream/Event in-band events (schemeIdUri, value, timescale, messageData).
 */
(function (root) {
  'use strict';

  var parser = {};

  function parseAttributeList(text) {
    var attrs = {};
    var re = /([A-Z0-9-]+)=("[^"]*"|[^,]*)/g;
    var match;
    while ((match = re.exec(text || ''))) {
      var value = match[2] || '';
      if (value.charAt(0) === '"' && value.charAt(value.length - 1) === '"') {
        value = value.slice(1, -1);
      }
      attrs[match[1]] = value;
    }
    return attrs;
  }

  /* ---------------- HLS ---------------- */

  function parseHls(text) {
    var result = {
      manifestType: 'media',
      variants: [],
      media: [],
      segments: [],
      targetDuration: '',
      playlistType: '',
      endList: false,
      encrypted: false,
      totalDuration: 0,
    };
    var lines = String(text || '').split(/\r?\n/).map(function (line) { return line.trim(); });
    if (lines.some(function (line) { return line.indexOf('#EXT-X-STREAM-INF') === 0; })) {
      result.manifestType = 'master';
    }
    lines.forEach(function (line, index) {
      if (line.indexOf('#EXT-X-STREAM-INF:') === 0) {
        var attrs = parseAttributeList(line.slice('#EXT-X-STREAM-INF:'.length));
        var next = '';
        for (var i = index + 1; i < lines.length; i += 1) {
          if (lines[i] && lines[i].charAt(0) !== '#') {
            next = lines[i];
            break;
          }
        }
        result.variants.push({
          bandwidth: attrs.BANDWIDTH || '',
          averageBandwidth: attrs['AVERAGE-BANDWIDTH'] || '',
          resolution: attrs.RESOLUTION || '',
          codecs: attrs.CODECS || '',
          frameRate: attrs['FRAME-RATE'] || '',
          audioGroup: attrs.AUDIO || '',
          subtitleGroup: attrs.SUBTITLES || '',
          name: attrs.NAME || '',
          url: next,
        });
      } else if (line.indexOf('#EXT-X-MEDIA:') === 0) {
        var media = parseAttributeList(line.slice('#EXT-X-MEDIA:'.length));
        result.media.push({
          type: media.TYPE || '',
          groupId: media['GROUP-ID'] || '',
          name: media.NAME || '',
          language: media.LANGUAGE || '',
          uri: media.URI || '',
          isDefault: media.DEFAULT === 'YES',
          autoSelect: media.AUTOSELECT === 'YES',
          forced: media.FORCED === 'YES',
          instreamId: media['INSTREAM-ID'] || '',
          characteristics: media.CHARACTERISTICS || '',
        });
      } else if (line.indexOf('#EXT-X-I-FRAME-STREAM-INF:') === 0) {
        var iframe = parseAttributeList(line.slice('#EXT-X-I-FRAME-STREAM-INF:'.length));
        result.variants.push({
          bandwidth: iframe.BANDWIDTH || '',
          averageBandwidth: '',
          resolution: iframe.RESOLUTION || '',
          codecs: iframe.CODECS || '',
          frameRate: '',
          audioGroup: '',
          subtitleGroup: '',
          name: iframe.NAME || 'I-frame',
          url: iframe.URI || '',
          iFrameOnly: true,
        });
      }
    });
    if (result.manifestType === 'master') {
      return result;
    }
    var duration = null;
    lines.forEach(function (line) {
      if (line.indexOf('#EXT-X-TARGETDURATION:') === 0) {
        result.targetDuration = line.slice('#EXT-X-TARGETDURATION:'.length).trim();
      } else if (line.indexOf('#EXT-X-PLAYLIST-TYPE:') === 0) {
        result.playlistType = line.slice('#EXT-X-PLAYLIST-TYPE:'.length).trim();
      } else if (line === '#EXT-X-ENDLIST') {
        result.endList = true;
      } else if (line.indexOf('#EXT-X-KEY:') === 0) {
        if (/METHOD=(?!NONE)/.test(line)) {
          result.encrypted = true;
        }
      } else if (line.indexOf('#EXTINF:') === 0) {
        var value = parseFloat(line.slice('#EXTINF:'.length));
        duration = isFinite(value) ? value : null;
      } else if (line && line.charAt(0) !== '#') {
        var segmentDuration = duration || 0;
        result.segments.push({ url: line, duration: segmentDuration });
        result.totalDuration += segmentDuration;
        duration = null;
      }
    });
    return result;
  }

  /* ---------------- Minimal XML reader for DASH ---------------- */

  function localName(name) {
    var idx = name.indexOf(':');
    return idx >= 0 ? name.slice(idx + 1) : name;
  }

  function decodeXmlEntities(text) {
    return String(text || '').replace(/&(#x[0-9a-fA-F]+|#\d+|amp|lt|gt|quot|apos);/g, function (all, code) {
      if (code === 'amp') return '&';
      if (code === 'lt') return '<';
      if (code === 'gt') return '>';
      if (code === 'quot') return '"';
      if (code === 'apos') return "'";
      if (code.charAt(0) === '#') {
        var num = code.charAt(1) === 'x' || code.charAt(1) === 'X' ? parseInt(code.slice(2), 16) : parseInt(code.slice(1), 10);
        if (isFinite(num) && num > 0 && num <= 0x10FFFF) {
          try { return String.fromCodePoint(num); } catch (_) { return all; }
        }
      }
      return all;
    });
  }

  /* Lightweight XML reader with text content (used for BaseURL etc.). */
  function parseXml(text) {
    var root = { name: '#document', local: '#document', attrs: {}, children: [], parent: null, text: '' };
    var stack = [root];
    var tokenRe = /<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!\[CDATA\[[\s\S]*?\]\]>|<!DOCTYPE[^>]*>|<\/[^>]+>|<[^>]+>|[^<]+/g;
    var match;
    var source = String(text || '');
    while ((match = tokenRe.exec(source))) {
      var token = match[0];
      if (token.charAt(0) !== '<') {
        var top = stack[stack.length - 1];
        if (top) {
          top.text = (top.text || '') + decodeXmlEntities(token);
        }
        continue;
      }
      if (token.indexOf('<![CDATA[') === 0) {
        var cdataTop = stack[stack.length - 1];
        if (cdataTop) {
          cdataTop.text = (cdataTop.text || '') + token.slice(9, -3);
        }
        continue;
      }
      if (token.indexOf('<!--') === 0 || token.indexOf('<?') === 0 || token.indexOf('<!') === 0) {
        continue;
      }
      if (token.indexOf('</') === 0) {
        var closeName = token.slice(2, -1).trim().split(/\s+/)[0];
        for (var i = stack.length - 1; i >= 1; i -= 1) {
          if (stack[i].local === localName(closeName)) {
            stack.length = i;
            break;
          }
        }
        continue;
      }
      var selfClosing = /\/\s*>$/.test(token);
      var inner = token.slice(1, token.length - (selfClosing ? 2 : 1));
      var nameMatch = /^([A-Za-z_][\w:.-]*)/.exec(inner);
      if (!nameMatch) {
        continue;
      }
      var name = nameMatch[1];
      var attrs = {};
      var attrRe = /([A-Za-z_][\w:.-]*)\s*=\s*("([^"]*)"|'([^']*)')/g;
      var attrMatch;
      var rest = inner.slice(name.length);
      while ((attrMatch = attrRe.exec(rest))) {
        attrs[attrMatch[1]] = decodeXmlEntities(attrMatch[3] !== undefined ? attrMatch[3] : attrMatch[4]);
      }
      var parent = stack[stack.length - 1];
      var element = { name: name, local: localName(name), attrs: attrs, children: [], parent: parent, text: '' };
      parent.children.push(element);
      if (!selfClosing) {
        stack.push(element);
      }
    }
    return root;
  }

  function attr(element, names) {
    if (!element) {
      return null;
    }
    for (var i = 0; i < names.length; i += 1) {
      if (Object.prototype.hasOwnProperty.call(element.attrs, names[i])) {
        return element.attrs[names[i]];
      }
    }
    var lower = names.map(function (n) { return n.toLowerCase(); });
    var keys = Object.keys(element.attrs);
    for (var k = 0; k < keys.length; k += 1) {
      if (lower.indexOf(keys[k].toLowerCase()) >= 0) {
        return element.attrs[keys[k]];
      }
    }
    return null;
  }

  function childElements(element, name) {
    return (element && element.children ? element.children : []).filter(function (child) { return child.local === name; });
  }

  function descendants(element, name, out) {
    var result = out || [];
    (element && element.children ? element.children : []).forEach(function (child) {
      if (child.local === name) {
        result.push(child);
      }
      descendants(child, name, result);
    });
    return result;
  }

  function firstChild(element, name) {
    var items = childElements(element, name);
    return items.length ? items[0] : null;
  }

  function baseUrlsOf(element) {
    return childElements(element, 'BaseURL').map(function (node) {
      return String(node.text || '').trim();
    }).filter(Boolean);
  }

  function joinUrl(base, ref) {
    var value = String(ref || '').trim();
    if (!value) {
      return '';
    }
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(value) || value.charAt(0) === '/' || value.indexOf('data:') === 0) {
      return value;
    }
    var prefix = String(base || '').trim();
    if (!prefix) {
      return value;
    }
    var cleanRef = value.replace(/^\.\//, '');
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(prefix)) {
      // Absolute base: resolve relative to its directory.
      if (prefix.charAt(prefix.length - 1) === '/') {
        return prefix + cleanRef;
      }
      var slash = prefix.lastIndexOf('/');
      var schemeEnd = prefix.indexOf('://') + 3;
      if (slash >= schemeEnd) {
        return prefix.slice(0, slash + 1) + cleanRef;
      }
      return prefix + '/' + cleanRef;
    }
    if (prefix.charAt(prefix.length - 1) === '/') {
      return prefix + cleanRef;
    }
    return prefix + '/' + cleanRef;
  }

  function resolveWithBases(baseChain, ref) {
    var value = String(ref || '').trim();
    if (!value) {
      return '';
    }
    var result = value;
    for (var i = baseChain.length - 1; i >= 0; i -= 1) {
      result = joinUrl(baseChain[i], result);
    }
    return result;
  }

  function elementFullText(node) {
    if (!node) {
      return '';
    }
    var out = String(node.text || '');
    (node.children || []).forEach(function (child) {
      out += elementFullText(child);
    });
    return out;
  }

  /* XLink attributes on DASH elements (`xlink:href`, `xlink:actuate`, ...). */
  function xlinkOf(element, baseChain, context) {
    if (!element || !element.attrs) {
      return null;
    }
    var keys = Object.keys(element.attrs);
    function pick(local) {
      for (var i = 0; i < keys.length; i += 1) {
        var lower = keys[i].toLowerCase();
        if (lower === 'xlink:' + local) {
          return element.attrs[keys[i]];
        }
      }
      return '';
    }
    var href = pick('href');
    if (!href || !String(href).trim()) {
      return null;
    }
    href = String(href).trim();
    return {
      element: (element.local || element.name || '').replace(/^.*:/, ''),
      context: context || '',
      href: href,
      actuate: pick('actuate'),
      type: pick('type'),
      show: pick('show'),
      role: pick('role'),
      resolvedHref: baseChain ? resolveWithBases(baseChain, href) : href,
    };
  }

  function parseDash(text) {
    var result = {
      type: '',
      duration: '',
      minBufferTime: '',
      profiles: '',
      publishTime: '',
      drm: [],
      periods: [],
      representations: [],
      segments: [],
      segmentLists: [],
      segmentBases: [],
      baseUrls: [],
      xlinks: [],
      eventStreams: [],
      hasXlink: false,
      error: '',
    };
    var source = String(text || '');
    if (!source.trim()) {
      result.error = 'manifest is empty';
      return result;
    }
    var doc;
    try {
      doc = parseXml(source);
    } catch (err) {
      result.error = err && err.message ? err.message : 'XML parse error';
      return result;
    }
    if (!doc.children.length) {
      result.error = 'manifest is not well-formed XML';
      return result;
    }
    var mpd = null;
    for (var c = 0; c < doc.children.length; c += 1) {
      if (doc.children[c].local === 'MPD') {
        mpd = doc.children[c];
        break;
      }
      if (doc.children[c].local === 'parsererror') {
        result.error = 'manifest is not well-formed XML';
        return result;
      }
    }
    if (!mpd) {
      result.error = 'root element is not MPD';
      return result;
    }
    result.type = attr(mpd, ['type']) || '';
    result.duration = attr(mpd, ['mediaPresentationDuration']) || '';
    result.minBufferTime = attr(mpd, ['minBufferTime']) || '';
    result.profiles = attr(mpd, ['profiles']) || '';
    result.publishTime = attr(mpd, ['publishTime']) || '';

    // DRM / ContentProtection detection (scheme URIs reported verbatim).
    var seenSchemes = {};
    descendants(mpd, 'ContentProtection').forEach(function (node) {
      var scheme = attr(node, ['schemeIdUri']) || '(unspecified scheme)';
      var value = attr(node, ['value']) || '';
      var kid = attr(node, ['cenc:default_KID', 'default_KID']) || '';
      var entry = { schemeIdUri: scheme, value: value, keyId: kid };
      result.drm.push(entry);
      seenSchemes[scheme] = true;
    });

    var mpdBases = baseUrlsOf(mpd);
    result.baseUrls = mpdBases.slice();
    var mpdXlink = xlinkOf(mpd, mpdBases, 'MPD');
    if (mpdXlink) {
      mpdXlink.periodId = '';
      result.xlinks.push(mpdXlink);
    }
    var periods = childElements(mpd, 'Period');
    if (!periods.length) {
      periods = [{ local: 'Period', name: 'Period', attrs: {}, children: [], text: '' }];
    }
    var totalRepresentations = 0;
    periods.forEach(function (period, periodIndex) {
      var periodId = attr(period, ['id']) || String(periodIndex + 1);
      var periodXlink = xlinkOf(period, mpdBases, 'Period ' + periodId);
      if (periodXlink) {
        periodXlink.periodId = periodId;
        result.xlinks.push(periodXlink);
      }
      var periodRecord = {
        id: periodId,
        index: periodIndex,
        start: attr(period, ['start']) || (periodIndex === 0 ? 'PT0S' : ''),
        duration: attr(period, ['duration']) || (periods.length === 1 ? result.duration : ''),
        baseUrls: baseUrlsOf(period),
        representations: 0,
        remote: Boolean(periodXlink),
        xlinkHref: periodXlink ? periodXlink.href : '',
        xlinkActuate: periodXlink ? periodXlink.actuate : '',
        xlinkResolvedHref: periodXlink ? periodXlink.resolvedHref : '',
      };
      result.periods.push(periodRecord);
      var periodBases = mpdBases.concat(periodRecord.baseUrls);
      // EventStream / Event (in-band DASH events; remote streams may use XLink).
      childElements(period, 'EventStream').forEach(function (streamNode) {
        var schemeIdUri = attr(streamNode, ['schemeIdUri']) || '';
        var eventValue = attr(streamNode, ['value']) || '';
        var timescaleText = attr(streamNode, ['timescale']) || '1';
        var timescale = Number(timescaleText);
        if (!isFinite(timescale) || timescale <= 0) {
          timescale = 1;
        }
        var ptoText = attr(streamNode, ['presentationTimeOffset']) || '0';
        var pto = Number(ptoText);
        if (!isFinite(pto)) {
          pto = 0;
        }
        var streamXlink = xlinkOf(streamNode, periodBases, 'EventStream ' + schemeIdUri + ' in period ' + periodId);
        if (streamXlink) {
          streamXlink.periodId = periodId;
          result.xlinks.push(streamXlink);
        }
        var events = childElements(streamNode, 'Event').map(function (eventNode) {
          var ptText = attr(eventNode, ['presentationTime']) || '0';
          var pt = Number(ptText);
          if (!isFinite(pt)) {
            pt = 0;
          }
          var durationText = attr(eventNode, ['duration']);
          var duration = durationText === null ? '' : durationText;
          var message = elementFullText(eventNode).trim();
          return {
            presentationTime: ptText,
            presentationTimeMs: (pt / timescale) * 1000,
            duration: duration,
            id: attr(eventNode, ['id']) || '',
            messageData: message,
          };
        });
        result.eventStreams.push({
          periodId: periodId,
          schemeIdUri: schemeIdUri,
          value: eventValue,
          timescale: String(timescale),
          presentationTimeOffset: String(pto),
          xlinkHref: streamXlink ? streamXlink.href : '',
          xlinkResolvedHref: streamXlink ? streamXlink.resolvedHref : '',
          events: events,
        });
      });
      var adaptations = childElements(period, 'AdaptationSet');
      adaptations.forEach(function (adaptation) {
        var adaptationBases = baseUrlsOf(adaptation);
        var adaptationXlink = xlinkOf(adaptation, periodBases, 'AdaptationSet in period ' + periodId);
        if (adaptationXlink) {
          adaptationXlink.periodId = periodId;
          result.xlinks.push(adaptationXlink);
        }
        var adaptationTemplate = firstChild(adaptation, 'SegmentTemplate');
        var adaptationList = firstChild(adaptation, 'SegmentList');
        var adaptationBase = firstChild(adaptation, 'SegmentBase');
        var reps = childElements(adaptation, 'Representation');
        if (!reps.length) {
          descendants(adaptation, 'Representation').forEach(function (rep) {
            var parent = rep.parent;
            while (parent && parent !== adaptation && parent.local !== 'AdaptationSet') {
              parent = parent.parent;
            }
            if (parent === adaptation) {
              reps.push(rep);
            }
          });
        }
        reps.forEach(function (rep, repIndex) {
          totalRepresentations += 1;
          periodRecord.representations += 1;
          var repId = attr(rep, ['id']) || 'rep-' + (repIndex + 1);
          var bandwidth = attr(rep, ['bandwidth']) || '';
          var codecs = attr(rep, ['codecs']) || attr(adaptation, ['codecs']) || '';
          var mimeType = attr(rep, ['mimeType']) || attr(adaptation, ['mimeType']) || '';
          var contentType = attr(adaptation, ['contentType']) || attr(rep, ['contentType']) || '';
          var width = attr(rep, ['width']) || attr(adaptation, ['width']) || '';
          var height = attr(rep, ['height']) || attr(adaptation, ['height']) || '';
          var repBases = baseUrlsOf(rep);
          var baseChain = periodBases.concat(adaptationBases, repBases);
          var repXlink = xlinkOf(rep, baseChain, 'Representation ' + repId + ' in period ' + periodId);
          if (repXlink) {
            repXlink.periodId = periodId;
            repXlink.representationId = repId;
            result.xlinks.push(repXlink);
          }
          var templateNode = firstChild(rep, 'SegmentTemplate') || adaptationTemplate;
          var listNode = firstChild(rep, 'SegmentList') || adaptationList;
          var baseNode = firstChild(rep, 'SegmentBase') || adaptationBase;
          [templateNode, listNode, baseNode].forEach(function (container, containerIndex) {
            if (!container) {
              return;
            }
            var kind = ['SegmentTemplate', 'SegmentList', 'SegmentBase'][containerIndex];
            var containerXlink = xlinkOf(container, baseChain, kind + ' of Representation ' + repId + ' in period ' + periodId);
            if (containerXlink) {
              containerXlink.periodId = periodId;
              containerXlink.representationId = repId;
              result.xlinks.push(containerXlink);
            }
          });
          var fill = function (pattern, number, time) {
            return String(pattern || '')
              .replace(/\$RepresentationID\$/g, repId)
              .replace(/\$Bandwidth\$/g, bandwidth || '0')
              .replace(/\$Number(?:%0(\d+)d)?\$/g, function (_, w) { return String(number).padStart(w ? Number(w) : 1, '0'); })
              .replace(/\$Time(?:%0(\d+)d)?\$/g, function (_, w) { return String(time).padStart(w ? Number(w) : 1, '0'); });
          };
          var representation = {
            kind: 'representation',
            periodId: periodId,
            periodIndex: periodIndex,
            id: repId,
            bandwidth: bandwidth,
            codecs: codecs,
            mimeType: mimeType,
            contentType: contentType,
            width: width,
            height: height,
            audioSamplingRate: attr(rep, ['audioSamplingRate']) || attr(adaptation, ['audioSamplingRate']) || '',
            baseUrls: baseChain.filter(Boolean),
            baseUrl: baseChain.reduce(function (acc, item) { return joinUrl(acc, item); }, ''),
            xlinkHref: repXlink ? repXlink.href : '',
            remote: Boolean(repXlink),
            segmentKind: 'none',
            template: '',
            segmentCount: 0,
            urls: [],
            segmentList: null,
            segmentBase: null,
          };
          // SegmentTemplate (duration-based or SegmentTimeline).
          if (templateNode) {
            representation.segmentKind = 'template';
            var media = attr(templateNode, ['media']) || '';
            var init = attr(templateNode, ['initialization']) || '';
            var startNumber = Number(attr(templateNode, ['startNumber']) || '1');
            var duration = attr(templateNode, ['duration']) || '';
            var timescale = attr(templateNode, ['timescale']) || '1';
            var presentationTimeOffset = attr(templateNode, ['presentationTimeOffset']) || '0';
            representation.template = 'media ' + (media || '—') + ' · init ' + (init || '—') + ' · startNumber ' + startNumber + ' · duration ' + (duration || '—') + '/' + timescale + ' · pto ' + presentationTimeOffset;
            var sampleUrls = [];
            if (init && media) {
              sampleUrls.push({ url: resolveWithBases(baseChain, fill(init, startNumber, 0)), kind: 'init' });
            }
            var timeline = childElements(templateNode, 'SegmentTimeline');
            var timelineEntries = [];
            timeline.forEach(function (tl) {
              childElements(tl, 'S').forEach(function (s) { timelineEntries.push(s); });
            });
            if (timelineEntries.length) {
              var time = 0;
              var count = 0;
              for (var t = 0; t < timelineEntries.length && count < 10; t += 1) {
                var node = timelineEntries[t];
                var explicitTime = attr(node, ['t']);
                if (explicitTime !== null) {
                  time = Number(explicitTime);
                }
                var d = Number(attr(node, ['d']) || '0');
                var r = Number(attr(node, ['r']) || '0');
                for (var k = 0; k <= r && count < 10; k += 1) {
                  if (media) {
                    sampleUrls.push({ url: resolveWithBases(baseChain, fill(media, startNumber + count, time)), kind: 'segment', time: time, duration: d });
                  }
                  time += d;
                  count += 1;
                }
              }
              representation.segmentCount = count;
              representation.timeline = true;
            } else if (media && duration) {
              var sample = 6;
              var unit = Number(timescale) || 1;
              for (var i = 0; i < sample; i += 1) {
                sampleUrls.push({ url: resolveWithBases(baseChain, fill(media, startNumber + i, i * Number(duration))), kind: 'segment', time: i * Number(duration), duration: Number(duration), timescale: unit });
              }
              representation.segmentCount = sample;
            }
            representation.urls = sampleUrls.map(function (item) { return item.url; });
            if (representation.segmentCount === 0 && sampleUrls.length) {
              representation.segmentCount = sampleUrls.length;
            }
          } else if (listNode) {
            representation.segmentKind = 'list';
            var listDuration = attr(listNode, ['duration']) || '';
            var listTimescale = attr(listNode, ['timescale']) || '1';
            var initNode = firstChild(listNode, 'Initialization');
            var listInit = initNode ? attr(initNode, ['sourceURL']) : null;
            if (listInit) {
              representation.urls.push(resolveWithBases(baseChain, listInit));
            }
            var segmentUrls = childElements(listNode, 'SegmentURL');
            segmentUrls.slice(0, 10).forEach(function (segNode) {
              var mediaUrl = attr(segNode, ['media']);
              if (mediaUrl) {
                representation.urls.push(resolveWithBases(baseChain, mediaUrl));
              }
            });
            representation.segmentCount = segmentUrls.length;
            representation.segmentList = {
              duration: listDuration,
              timescale: listTimescale,
              initialization: listInit || '',
              segmentUrls: segmentUrls.length,
            };
            result.segmentLists.push({
              periodId: periodId,
              representationId: repId,
              duration: listDuration,
              timescale: listTimescale,
              initialization: listInit || '',
              count: segmentUrls.length,
            });
          } else if (baseNode) {
            representation.segmentKind = 'base';
            var indexRange = attr(baseNode, ['indexRange']) || '';
            var timescaleBase = attr(baseNode, ['timescale']) || '1';
            var pto = attr(baseNode, ['presentationTimeOffset']) || '0';
            var initBaseNode = firstChild(baseNode, 'Initialization');
            var initSource = initBaseNode ? attr(initBaseNode, ['sourceURL']) : null;
            var initRange = initBaseNode ? attr(initBaseNode, ['range']) : null;
            representation.segmentBase = {
              indexRange: indexRange,
              timescale: timescaleBase,
              presentationTimeOffset: pto,
              initializationSource: initSource || '',
              initializationRange: initRange || '',
            };
            if (initSource) {
              representation.urls.push(resolveWithBases(baseChain, initSource));
            }
            representation.urls.push(resolveWithBases(baseChain, '') || repId);
            representation.segmentCount = 1;
            representation.template = 'SegmentBase indexRange ' + (indexRange || '—') + ' · timescale ' + timescaleBase + ' · initialization ' + (initSource || '—') + (initRange ? ' range ' + initRange : '');
            result.segmentBases.push({
              periodId: periodId,
              representationId: repId,
              indexRange: indexRange,
              timescale: timescaleBase,
              initialization: initSource || '',
              initializationRange: initRange || '',
            });
          } else if (repBases.length || adaptationBases.length || periodRecord.baseUrls.length) {
            representation.segmentKind = 'baseurl';
            representation.urls.push(resolveWithBases(baseChain, '') || repId);
          }
          result.representations.push(representation);
          representation.urls.forEach(function (url, idx) {
            if (result.segments.length < 36) {
              result.segments.push({
                periodId: periodId,
                representationId: repId,
                url: url,
                kind: representation.segmentKind === 'baseurl' ? 'base' : (idx === 0 && representation.urls.length > 1 && (representation.segmentKind === 'template' || representation.segmentKind === 'list') && /init|\.mp4$/.test(url) && representation.segmentKind === 'template' && representation.template.indexOf('init ' + (url.split('/').pop() || '')) >= 0 ? 'init' : 'segment'),
              });
            }
          });
        });
      });
    });
    result.totalRepresentations = totalRepresentations;
    result.hasXlink = result.xlinks.length > 0;
    return result;
  }

  parser.parseAttributeList = parseAttributeList;
  parser.parseHls = parseHls;
  parser.parseDash = parseDash;
  parser.localName = localName;
  parser.version = 2;

  root.OCPreviewParse = parser;
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = parser;
  }
})(typeof globalThis !== 'undefined' ? globalThis : this);
