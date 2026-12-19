// Node fixture tests for ui/preview-parse.js (run via cargo test followup2_test or `node tests/preview_parse_test.js`).
'use strict';
const assert = require('assert');
const path = require('path');
const P = require(path.join(__dirname, '..', 'ui', 'preview-parse.js'));

/* ---------------- HLS master: variants + EXT-X-MEDIA alternate renditions ---------------- */
const hlsMaster = [
  '#EXTM3U',
  '#EXT-X-VERSION:6',
  '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English",LANGUAGE="en",DEFAULT=YES,AUTOSELECT=YES,URI="audio/en.m3u8"',
  '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Español",LANGUAGE="es",URI="audio/es.m3u8"',
  '#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="English CC",LANGUAGE="en",DEFAULT=YES,URI="subs/en.m3u8"',
  '#EXT-X-MEDIA:TYPE=CLOSED-CAPTIONS,GROUP-ID="cc",NAME="CC1",INSTREAM-ID="CC1"',
  '#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720,CODECS="avc1.64001f,mp4a.40.2",AUDIO="aud",SUBTITLES="subs",FRAME-RATE=30.000',
  'video/720p/index.m3u8',
  '#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",AUDIO="aud"',
  'video/1080p/index.m3u8',
].join('\n');
const master = P.parseHls(hlsMaster);
assert.strictEqual(master.manifestType, 'master');
assert.strictEqual(master.variants.length, 2);
assert.strictEqual(master.variants[0].resolution, '1280x720');
assert.strictEqual(master.variants[0].bandwidth, '2500000');
assert.strictEqual(master.variants[0].audioGroup, 'aud');
assert.strictEqual(master.variants[0].subtitleGroup, 'subs');
assert.strictEqual(master.variants[0].frameRate, '30.000');
assert.strictEqual(master.variants[0].url, 'video/720p/index.m3u8');
assert.strictEqual(master.variants[1].url, 'video/1080p/index.m3u8');
assert.strictEqual(master.media.length, 4);
assert.strictEqual(master.media[0].type, 'AUDIO');
assert.strictEqual(master.media[0].groupId, 'aud');
assert.strictEqual(master.media[0].language, 'en');
assert.strictEqual(master.media[0].uri, 'audio/en.m3u8');
assert.strictEqual(master.media[0].isDefault, true);
assert.strictEqual(master.media[0].autoSelect, true);
assert.strictEqual(master.media[1].language, 'es');
assert.strictEqual(master.media[2].type, 'SUBTITLES');
assert.strictEqual(master.media[2].uri, 'subs/en.m3u8');
assert.strictEqual(master.media[3].type, 'CLOSED-CAPTIONS');
assert.strictEqual(master.media[3].instreamId, 'CC1');
assert.strictEqual(master.media[3].uri, '');

/* ---------------- HLS media playlist: segments, encryption, VOD ---------------- */
const hlsMedia = [
  '#EXTM3U',
  '#EXT-X-VERSION:3',
  '#EXT-X-TARGETDURATION:4',
  '#EXT-X-PLAYLIST-TYPE:VOD',
  '#EXT-X-KEY:METHOD=AES-128,URI="key.bin"',
  '#EXTINF:4.0,',
  'seg0.ts',
  '#EXTINF:2.5,',
  'seg1.ts',
  '#EXT-X-ENDLIST',
].join('\n');
const media = P.parseHls(hlsMedia);
assert.strictEqual(media.manifestType, 'media');
assert.strictEqual(media.endList, true);
assert.strictEqual(media.playlistType, 'VOD');
assert.strictEqual(media.encrypted, true);
assert.strictEqual(media.targetDuration, '4');
assert.strictEqual(media.segments.length, 2);
assert.deepStrictEqual(media.segments.map((s) => s.url), ['seg0.ts', 'seg1.ts']);
assert.strictEqual(media.segments[0].duration, 4);
assert.strictEqual(media.segments[1].duration, 2.5);
assert.strictEqual(media.totalDuration, 6.5);

/* ---------------- DASH multi-Period: BaseURL, SegmentTemplate/Timeline, SegmentList, SegmentBase, DRM ---------------- */
const dash = `<?xml version="1.0" encoding="UTF-8"?>
<!-- multi-period fixture -->
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013" type="dynamic" mediaPresentationDuration="PT20S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-live:2011">
  <BaseURL>https://media.example/live/</BaseURL>
  <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc" cenc:default_KID="abcd-1234"/>
  <ContentProtection schemeIdUri="urn:uuid:00000000-0000-0000-0000-000000000001" value="sample"/>
  <Period id="p1" start="PT0S">
    <BaseURL>period1/</BaseURL>
    <AdaptationSet mimeType="video/mp4" contentType="video">
      <Representation id="v720" bandwidth="2500000" codecs="avc1.64001f" width="1280" height="720">
        <BaseURL>video720/</BaseURL>
        <SegmentTemplate timescale="1000" initialization="init-$RepresentationID$.mp4" media="seg-$RepresentationID$-$Number%05d$.m4s" startNumber="1" duration="2000"/>
      </Representation>
      <Representation id="v1080" bandwidth="6000000" codecs="avc1.640028" width="1920" height="1080">
        <SegmentTemplate timescale="1000" initialization="init-$RepresentationID$.mp4" media="chunk-$RepresentationID$-$Time$.m4s" startNumber="1">
          <SegmentTimeline><S t="0" d="4000" r="1"/><S d="2000"/></SegmentTimeline>
        </SegmentTemplate>
      </Representation>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4" contentType="audio">
      <Representation id="a1" bandwidth="128000" codecs="mp4a.40.2" audioSamplingRate="48000">
        <SegmentList timescale="1000" duration="4000">
          <Initialization sourceURL="audio/init.mp4"/>
          <SegmentURL media="audio/seg-1.m4s"/>
          <SegmentURL media="audio/seg-2.m4s"/>
        </SegmentList>
      </Representation>
    </AdaptationSet>
  </Period>
  <Period id="p2" start="PT10S" duration="PT10S">
    <BaseURL>period2/</BaseURL>
    <AdaptationSet mimeType="video/mp4" contentType="video">
      <Representation id="v720b" bandwidth="2500000" codecs="avc1.64001f" width="1280" height="720">
        <SegmentBase timescale="1000" indexRange="720-1040" presentationTimeOffset="0">
          <Initialization sourceURL="video720/init.mp4" range="0-719"/>
        </SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>`;
const parsed = P.parseDash(dash);
assert.strictEqual(parsed.error, '');
assert.strictEqual(parsed.type, 'dynamic');
assert.strictEqual(parsed.duration, 'PT20S');
assert.strictEqual(parsed.minBufferTime, 'PT2S');
assert.ok(parsed.profiles.includes('isoff-live'));
assert.deepStrictEqual(parsed.baseUrls, ['https://media.example/live/']);
// DRM detection
assert.strictEqual(parsed.drm.length, 2);
assert.strictEqual(parsed.drm[0].schemeIdUri, 'urn:mpeg:dash:mp4protection:2011');
assert.strictEqual(parsed.drm[0].value, 'cenc');
assert.strictEqual(parsed.drm[0].keyId, 'abcd-1234');
assert.strictEqual(parsed.drm[1].schemeIdUri, 'urn:uuid:00000000-0000-0000-0000-000000000001');
// Multi-period timeline
assert.strictEqual(parsed.periods.length, 2);
assert.strictEqual(parsed.periods[0].id, 'p1');
assert.strictEqual(parsed.periods[0].start, 'PT0S');
assert.strictEqual(parsed.periods[0].representations, 3);
assert.strictEqual(parsed.periods[1].id, 'p2');
assert.strictEqual(parsed.periods[1].start, 'PT10S');
assert.strictEqual(parsed.periods[1].duration, 'PT10S');
assert.strictEqual(parsed.periods[1].representations, 1);
assert.strictEqual(parsed.representations.length, 4);
// BaseURL chain + SegmentTemplate duration-based
const v720 = parsed.representations.find((r) => r.id === 'v720');
assert.strictEqual(v720.periodId, 'p1');
assert.deepStrictEqual(v720.baseUrls, ['https://media.example/live/', 'period1/', 'video720/']);
assert.strictEqual(v720.baseUrl, 'https://media.example/live/period1/video720/');
assert.strictEqual(v720.segmentKind, 'template');
assert.strictEqual(v720.segmentCount, 6);
assert.strictEqual(v720.urls[0], 'https://media.example/live/period1/video720/init-v720.mp4');
assert.strictEqual(v720.urls[1], 'https://media.example/live/period1/video720/seg-v720-00001.m4s');
assert.strictEqual(v720.urls[6], 'https://media.example/live/period1/video720/seg-v720-00006.m4s');
assert.ok(v720.template.includes('startNumber 1'));
assert.strictEqual(v720.width, '1280');
assert.strictEqual(v720.height, '720');
// SegmentTimeline with $Time$
const v1080 = parsed.representations.find((r) => r.id === 'v1080');
assert.strictEqual(v1080.segmentCount, 3);
assert.strictEqual(v1080.urls[0], 'https://media.example/live/period1/init-v1080.mp4');
assert.strictEqual(v1080.urls[1], 'https://media.example/live/period1/chunk-v1080-0.m4s');
assert.strictEqual(v1080.urls[2], 'https://media.example/live/period1/chunk-v1080-4000.m4s');
assert.strictEqual(v1080.urls[3], 'https://media.example/live/period1/chunk-v1080-8000.m4s');
// SegmentList with Initialization + SegmentURL
const a1 = parsed.representations.find((r) => r.id === 'a1');
assert.strictEqual(a1.segmentKind, 'list');
assert.deepStrictEqual(a1.urls, [
  'https://media.example/live/period1/audio/init.mp4',
  'https://media.example/live/period1/audio/seg-1.m4s',
  'https://media.example/live/period1/audio/seg-2.m4s',
]);
assert.strictEqual(a1.segmentList.duration, '4000');
assert.strictEqual(a1.segmentList.timescale, '1000');
assert.strictEqual(a1.segmentList.segmentUrls, 2);
assert.strictEqual(parsed.segmentLists.length, 1);
assert.strictEqual(parsed.segmentLists[0].representationId, 'a1');
// SegmentBase with Initialization range
const v720b = parsed.representations.find((r) => r.id === 'v720b');
assert.strictEqual(v720b.periodId, 'p2');
assert.strictEqual(v720b.segmentKind, 'base');
assert.strictEqual(v720b.segmentBase.indexRange, '720-1040');
assert.strictEqual(v720b.segmentBase.initializationSource, 'video720/init.mp4');
assert.strictEqual(v720b.segmentBase.initializationRange, '0-719');
assert.strictEqual(v720b.urls[0], 'https://media.example/live/period2/video720/init.mp4');
assert.strictEqual(parsed.segmentBases.length, 1);
assert.strictEqual(parsed.segmentBases[0].indexRange, '720-1040');
// Segment samples carry period + representation ids for both periods.
assert.ok(parsed.segments.some((s) => s.periodId === 'p1' && s.representationId === 'v720'));
assert.ok(parsed.segments.some((s) => s.periodId === 'p2' && s.representationId === 'v720b'));

/* ---------------- DASH absolute Representation BaseURL + placeholder MPD + errors ---------------- */
const absDash = `<MPD type="static" mediaPresentationDuration="PT4S"><Period id="only"><AdaptationSet mimeType="video/mp4"><Representation id="r1" bandwidth="1000000"><BaseURL>https://cdn.example/full/video.mp4</BaseURL><SegmentBase indexRange="10-20"/></Representation></AdaptationSet></Period></MPD>`;
const abs = P.parseDash(absDash);
assert.strictEqual(abs.representations.length, 1);
assert.strictEqual(abs.representations[0].baseUrls[0], 'https://cdn.example/full/video.mp4');
assert.strictEqual(abs.representations[0].segmentKind, 'base');

const placeholder = P.parseDash('<MPD type="static"><Period id="1" start="PT0S"/></MPD>');
assert.strictEqual(placeholder.error, '');
assert.strictEqual(placeholder.periods.length, 1);
assert.strictEqual(placeholder.representations.length, 0);

const notMpd = P.parseDash('<Playlist><Item/></Playlist>');
assert.ok(notMpd.error.includes('root element is not MPD'));
assert.ok(P.parseDash('').error.length > 0);

/* ---------------- DASH XLink remote elements + EventStream/Event in-band events ---------------- */
const xlinkDash = `<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:xlink="http://www.w3.org/1999/xlink" type="dynamic" mediaPresentationDuration="PT20S" minBufferTime="PT2S">
  <BaseURL>https://media.example/live/</BaseURL>
  <Period id="p1" start="PT0S">
    <EventStream schemeIdUri="urn:example:ad" value="1" timescale="1000">
      <Event presentationTime="2000" duration="500" id="e1">hello</Event>
      <Event presentationTime="4000" duration="250" id="e2"><messageData>world &amp; more</messageData></Event>
    </EventStream>
    <AdaptationSet mimeType="video/mp4">
      <Representation id="v1" bandwidth="1000000" xlink:href="remote/rep.xml" xlink:actuate="onLoad"/>
    </AdaptationSet>
  </Period>
  <Period id="p2" start="PT10S" xlink:href="period2.mpd" xlink:actuate="onRequest" xlink:show="replace">
    <EventStream schemeIdUri="urn:example:remote" xlink:href="events.xml" xlink:actuate="onRequest"/>
  </Period>
</MPD>`;
const xl = P.parseDash(xlinkDash);
assert.strictEqual(xl.error, '');
assert.strictEqual(xl.hasXlink, true);
assert.strictEqual(xl.xlinks.length, 3, JSON.stringify(xl.xlinks));
const repXlink = xl.xlinks.find((x) => x.element === 'Representation');
assert.ok(repXlink, 'Representation xlink present');
assert.strictEqual(repXlink.href, 'remote/rep.xml');
assert.strictEqual(repXlink.actuate, 'onLoad');
assert.strictEqual(repXlink.periodId, 'p1');
assert.strictEqual(repXlink.representationId, 'v1');
assert.strictEqual(repXlink.resolvedHref, 'https://media.example/live/remote/rep.xml');
const periodXlink = xl.xlinks.find((x) => x.element === 'Period');
assert.ok(periodXlink, 'Period xlink present');
assert.strictEqual(periodXlink.href, 'period2.mpd');
assert.strictEqual(periodXlink.actuate, 'onRequest');
assert.strictEqual(periodXlink.show, 'replace');
assert.strictEqual(periodXlink.resolvedHref, 'https://media.example/live/period2.mpd');
const eventXlink = xl.xlinks.find((x) => x.element === 'EventStream');
assert.ok(eventXlink, 'EventStream xlink present');
assert.strictEqual(eventXlink.href, 'events.xml');
assert.strictEqual(eventXlink.periodId, 'p2');
assert.strictEqual(xl.periods[1].remote, true);
assert.strictEqual(xl.periods[1].xlinkHref, 'period2.mpd');
assert.strictEqual(xl.periods[1].xlinkActuate, 'onRequest');
assert.strictEqual(xl.periods[1].xlinkResolvedHref, 'https://media.example/live/period2.mpd');
assert.strictEqual(xl.periods[0].remote, false);
const remoteRep = xl.representations.find((r) => r.id === 'v1');
assert.strictEqual(remoteRep.remote, true);
assert.strictEqual(remoteRep.xlinkHref, 'remote/rep.xml');
assert.strictEqual(xl.eventStreams.length, 2, JSON.stringify(xl.eventStreams));
const ads = xl.eventStreams.find((s) => s.schemeIdUri === 'urn:example:ad');
assert.strictEqual(ads.periodId, 'p1');
assert.strictEqual(ads.value, '1');
assert.strictEqual(ads.timescale, '1000');
assert.strictEqual(ads.events.length, 2);
assert.strictEqual(ads.events[0].presentationTime, '2000');
assert.strictEqual(ads.events[0].presentationTimeMs, 2000);
assert.strictEqual(ads.events[0].duration, '500');
assert.strictEqual(ads.events[0].id, 'e1');
assert.strictEqual(ads.events[0].messageData, 'hello');
assert.strictEqual(ads.events[1].presentationTimeMs, 4000);
assert.strictEqual(ads.events[1].duration, '250');
assert.strictEqual(ads.events[1].id, 'e2');
assert.strictEqual(ads.events[1].messageData, 'world & more');
const remoteEvents = xl.eventStreams.find((s) => s.schemeIdUri === 'urn:example:remote');
assert.strictEqual(remoteEvents.periodId, 'p2');
assert.strictEqual(remoteEvents.xlinkHref, 'events.xml');
assert.strictEqual(remoteEvents.events.length, 0);
// Local MPDs without XLink still report hasXlink=false and empty event streams.
assert.strictEqual(parsed.hasXlink, false);
assert.deepStrictEqual(parsed.xlinks, []);
assert.deepStrictEqual(parsed.eventStreams, []);

console.log('preview_parse_test OK');
