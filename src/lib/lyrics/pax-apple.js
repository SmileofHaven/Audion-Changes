// @ts-nocheck
import fs from "fs";

// ─── Paxsenix (Apple Music / Deezer / Tidal download) ───────────────────────
const LYRICS_API_KEY = "sk-paxsenix-juhDM2h0Sp2gDYZ-WSQlLhN8nxwBprvOH28mmCu5sXJKfiW7";
const LYRICS_BASE_URL = "https://api.paxsenix.org";
const SEARCH_BASE_URL = "https://lyrics.paxsenix.org";

// ─── Tidal catalog endpoints (from index.js) ─────────────────────────────────
const TIDAL_SEARCH_ENDPOINTS = [
  "https://hund.qqdl.site",
  "https://katze.qqdl.site",
  "https://tidal.kinoplus.online",
  "https://maus.qqdl.site",
  "https://arran.monochrome.tf",
];
const TIDAL_DETAILS_ENDPOINT = "https://triton.squid.wtf";
const TIDAL_STREAM_ENDPOINTS = [
  "https://hifi-two.spotisaver.net",
  "https://triton.squid.wtf",
  "https://vogel.qqdl.site",
  "https://tidal.kinoplus.online",
  "https://katze.qqdl.site",
  "https://arran.monochrome.tf",
];
const TIDAL_UPTIME_SOURCES = [
  "https://tidal-uptime.jiffy-puffs-1j.workers.dev/",
  "https://tidal-uptime.props-76styles.workers.dev/",
];

// ─── Hardcoded test values ────────────────────────────────────────────────────
const TEST_TRACK_ID            = "1440859825";
const TEST_TRACK_URL           = "https://music.apple.com/us/album/beggin/1320780883?i=1320781379";
const TEST_SEARCH_QUERY        = "beggin maneskin";
const TEST_DEEZER_TRACK_ID     = "1093313332";   // Levitating ft. DaBaby
const TEST_TIDAL_TRACK_URL     = "https://tidal.com/browse/track/34439418"; // Beggin' – Måneskin
const TEST_TIDAL_TRACK_ID      = "34439418";     // Beggin' – Måneskin
const TEST_TIDAL_ARTIST_ID     = "3566315";      // Måneskin
const TEST_TIDAL_ALBUM_ID      = "121957521";    // Teatro d'ira: Vol. I

// ─── Helpers ──────────────────────────────────────────────────────────────────

/** @param {string} filename @param {unknown} data */
function saveJson(filename, data) {
  fs.writeFileSync(filename, JSON.stringify(data, null, 2));
  console.log(`  Saved to ${filename}`);
}

/** Pick a random item from an array. */
function pickRandom(arr) {
  return arr[Math.floor(Math.random() * arr.length)];
}

// ═════════════════════════════════════════════════════════════════════════════
// APPLE MUSIC  (paxsenix)
// ═════════════════════════════════════════════════════════════════════════════

/** Search Apple Music catalog. */
async function searchAppleMusic(query) {
  const endpoint = `${SEARCH_BASE_URL}/apple-music/search?${new URLSearchParams({ q: query })}`;
  console.log(`\nSearching Apple Music for: "${query}"`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, { headers: { accept: "application/json" } });
  const data = await response.json();
  console.log("Status:", response.status, "| Results:", Array.isArray(data) ? data.length : "N/A");
  saveJson("search-apple-response.json", data);
  return data;
}

/**
 * Search Apple Music catalog via api.paxsenix.org.
 * @param {string} query
 */
async function searchAppleMusicApi(query) {
  const endpoint = `${LYRICS_BASE_URL}/apple-music/search?${new URLSearchParams({ q: query })}`;
  console.log(`\nSearching Apple Music (api.paxsenix.org) for: "${query}"`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, {
    headers: {
      Authorization: `Bearer ${LYRICS_API_KEY}`,
      "Content-Type": "application/json",
    },
  });
  const data = await response.json();
  console.log("Status:", response.status, "| Results:", Array.isArray(data) ? data.length : "N/A");
  saveJson("search-apple-api-response.json", data);
  return data;
}

/**
 * Fetch Apple Music lyrics via api.paxsenix.org.
 * @param {{ url?: string, id?: string }} options
 */
async function getLyrics(options = {}) {
  const params = new URLSearchParams();
  if (options.url) params.append("url", options.url);
  if (options.id)  params.append("id", options.id);

  const endpoint = `${LYRICS_BASE_URL}/lyrics/applemusic?${params}`;
  const label = options.url ? "URL" : `ID: ${options.id}`;
  console.log(`\nFetching Apple Music lyrics by ${label}`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, {
    headers: {
      Authorization: `Bearer ${LYRICS_API_KEY}`,
      "Content-Type": "application/json",
    },
  });
  const data = await response.json();
  console.log("Status:", response.status, "| ok:", data.ok ?? "N/A");
  saveJson(options.url ? "lyrics-url-response.json" : "lyrics-id-response.json", data);
  return data;
}

/**
 * Fetch Apple Music lyrics via lyrics.paxsenix.org.
 * @param {string} id
 * @param {{ ttml?: boolean }} [options]
 */
async function getLyricsFromSearchBase(id, options = {}) {
  const params = new URLSearchParams({ id });
  if (options.ttml) params.append("ttml", "true");

  const endpoint = `${SEARCH_BASE_URL}/apple-music/lyrics?${params}`;
  console.log(`\nFetching Apple Music lyrics (search-base) for ID: ${id}${options.ttml ? " (TTML)" : ""}`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, { headers: { accept: "application/json" } });
  const data = await response.json();
  console.log("Status:", response.status, "| ok:", data.ok ?? "N/A");
  saveJson(options.ttml ? "lyrics-searchbase-ttml-response.json" : "lyrics-searchbase-response.json", data);
  return data;
}

// ═════════════════════════════════════════════════════════════════════════════
// DEEZER  (paxsenix)
// ═════════════════════════════════════════════════════════════════════════════

/** Fetch Deezer lyrics by track ID. */
async function getDeezerLyrics(id) {
  const endpoint = `${SEARCH_BASE_URL}/deezer/lyrics?${new URLSearchParams({ id })}`;
  console.log(`\nFetching Deezer lyrics for ID: ${id}`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, { headers: { accept: "application/json" } });
  const data = await response.json();
  console.log("Status:", response.status, "| ok:", data.ok ?? "N/A");
  saveJson("lyrics-deezer-response.json", data);
  return data;
}

// ═════════════════════════════════════════════════════════════════════════════
// TIDAL DOWNLOAD  (paxsenix – api.paxsenix.org/dl/tidal)
// ═════════════════════════════════════════════════════════════════════════════

/**
 * Download a Tidal track via api.paxsenix.org.
 * @param {string} url - Tidal track URL
 * @param {{ quality?: "LOW" | "HIGH" | "LOSSLESS" }} [options]
 */
async function downloadTidal(url, options = {}) {
  const params = new URLSearchParams({ url });
  if (options.quality) params.append("quality", options.quality);

  const endpoint = `${LYRICS_BASE_URL}/dl/tidal?${params}`;
  console.log(`\nDownloading Tidal track: ${url}${options.quality ? ` (quality: ${options.quality})` : ""}`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, {
    headers: {
      Authorization: `Bearer ${LYRICS_API_KEY}`,
      "Content-Type": "application/json",
    },
  });
  const data = await response.json();
  console.log("Status:", response.status, "| ok:", data.ok ?? "N/A");
  if (data.url)       console.log("URL:", data.url);
  if (data.directUrl) console.log("Direct URL:", data.directUrl);

  const suffix = options.quality ? `-${options.quality.toLowerCase()}` : "";
  saveJson(`tidal-dl${suffix}-response.json`, data);
  return data;
}

// ═════════════════════════════════════════════════════════════════════════════
// TIDAL CATALOG  (index.js endpoints)
// ═════════════════════════════════════════════════════════════════════════════

/**
 * Search Tidal catalog.
 * @param {string} query
 * @param {"track"|"artist"|"album"} [mode]
 */
async function searchTidal(query, mode = "track") {
  const paramMap = { track: "s", artist: "a", album: "al" };
  const param = paramMap[mode] ?? "s";

  const baseUrl = pickRandom(TIDAL_SEARCH_ENDPOINTS);
  const endpoint = `${baseUrl}/search/?${param}=${encodeURIComponent(query)}`;
  console.log(`\nSearching Tidal (${mode}): "${query}"`);
  console.log("Requesting:", endpoint);

  const response = await fetch(endpoint, { headers: { accept: "application/json" } });
  const data = await response.json();
  const items = data?.data?.items ?? data?.data?.artists?.items ?? data?.data?.albums?.items ?? [];
  console.log("Status:", response.status, "| Results:", items.length);
  saveJson(`tidal-search-${mode}-response.json`, data);
  return data;
}

/**
 * Fetch Tidal track stream manifest.
 * Mirrors the quality fallback chain from index.js.
 * @param {string|number} trackId
 * @param {"LOSSLESS"|"HIGH"|"LOW"|"HI_RES"} [quality]
 */
async function getTidalStream(trackId, quality = "LOSSLESS") {
  const QUALITY_FALLBACKS = {
    HI_RES:   ["LOSSLESS", "HIGH", "LOW"],
    LOSSLESS: ["HIGH", "LOW"],
    HIGH:     ["LOSSLESS", "LOW"],
    LOW:      ["HIGH", "LOSSLESS"],
  };

  const qualitiesToTry = [quality, ...(QUALITY_FALLBACKS[quality] ?? [])];

  for (const q of qualitiesToTry) {
    for (const baseUrl of TIDAL_STREAM_ENDPOINTS) {
      const endpoint = `${baseUrl}/track/?id=${trackId}&quality=${q}`;
      console.log(`\nFetching Tidal stream | ID: ${trackId} | Quality: ${q}`);
      console.log("Requesting:", endpoint);

      try {
        const response = await fetch(endpoint, { headers: { accept: "application/json" } });
        if (!response.ok) {
          console.warn(`  HTTP ${response.status} – skipping mirror`);
          continue;
        }
        const data = await response.json();
        if (!data?.data?.manifest) {
          console.warn("  No manifest – skipping mirror");
          continue;
        }
        console.log("  audioQuality:", data.data.audioQuality);
        console.log("  manifestMimeType:", data.data.manifestMimeType);
        saveJson(`tidal-stream-${q.toLowerCase()}-response.json`, data);
        return data;
      } catch (err) {
        console.warn(`  Error: ${err.message}`);
      }
    }
    console.warn(`  All mirrors exhausted for quality ${q}, trying next tier…`);
  }

  throw new Error(`All stream mirrors and quality tiers exhausted for track ${trackId}`);
}

/**
 * Fetch Tidal artist details.
 * Endpoint: GET /artist/?f=<artistId>  (DETAILS + SEARCH fallback)
 * @param {string|number} artistId
 */
async function getTidalArtist(artistId) {
  const endpoints = [
    TIDAL_DETAILS_ENDPOINT,
    ...TIDAL_SEARCH_ENDPOINTS,
  ];

  for (const baseUrl of endpoints) {
    const endpoint = `${baseUrl}/artist/?f=${artistId}`;
    console.log(`\nFetching Tidal artist details | ID: ${artistId}`);
    console.log("Requesting:", endpoint);

    try {
      const response = await fetch(endpoint, { headers: { accept: "application/json" } });
      if (!response.ok) { console.warn(`  HTTP ${response.status} – trying next`); continue; }
      const data = await response.json();
      console.log("Status:", response.status);
      saveJson("tidal-artist-response.json", data);
      return data;
    } catch (err) {
      console.warn(`  Error: ${err.message} – trying next`);
    }
  }

  throw new Error(`All endpoints failed for artist ${artistId}`);
}

/**
 * Fetch Tidal album details + tracklist.
 * Endpoint: GET /album/?id=<albumId>  (DETAILS + SEARCH fallback)
 * @param {string|number} albumId
 */
async function getTidalAlbum(albumId) {
  const endpoints = [
    TIDAL_DETAILS_ENDPOINT,
    ...TIDAL_SEARCH_ENDPOINTS,
  ];

  for (const baseUrl of endpoints) {
    const endpoint = `${baseUrl}/album/?id=${albumId}`;
    console.log(`\nFetching Tidal album details | ID: ${albumId}`);
    console.log("Requesting:", endpoint);

    try {
      const response = await fetch(endpoint, { headers: { accept: "application/json" } });
      if (!response.ok) { console.warn(`  HTTP ${response.status} – trying next`); continue; }
      const data = await response.json();
      console.log("Status:", response.status);
      saveJson("tidal-album-response.json", data);
      return data;
    } catch (err) {
      console.warn(`  Error: ${err.message} – trying next`);
    }
  }

  throw new Error(`All endpoints failed for album ${albumId}`);
}

/**
 * Fetch live endpoint config from the uptime sources used by index.js.
 * Returns the raw JSON payload (api[], streaming[], down[]).
 */
async function getTidalEndpointConfig() {
  for (const sourceUrl of TIDAL_UPTIME_SOURCES) {
    console.log(`\nFetching Tidal endpoint config from: ${sourceUrl}`);
    try {
      const response = await fetch(sourceUrl, { headers: { accept: "application/json" } });
      if (!response.ok) { console.warn(`  HTTP ${response.status} – trying next source`); continue; }
      const data = await response.json();
      console.log("Status:", response.status);
      console.log("  API endpoints up:", Array.isArray(data.api) ? data.api.length : "N/A");
      console.log("  Stream endpoints up:", Array.isArray(data.streaming) ? data.streaming.length : "N/A");
      console.log("  Down:", Array.isArray(data.down) ? data.down.length : "N/A");
      saveJson("tidal-endpoint-config-response.json", data);
      return data;
    } catch (err) {
      console.warn(`  Error: ${err.message} – trying next source`);
    }
  }
  throw new Error("All uptime sources failed");
}

// ═════════════════════════════════════════════════════════════════════════════
// TEST RUNNERS
// ═════════════════════════════════════════════════════════════════════════════

async function runLyricsTests() {
  console.log("=== Apple Music Lyrics Tests ===");
  console.log("\n--- Test 1: By URL (api.paxsenix.org) ---");
  await getLyrics({ url: TEST_TRACK_URL });
  console.log("\n--- Test 2: By ID (api.paxsenix.org) ---");
  await getLyrics({ id: TEST_TRACK_ID });
  console.log("\n--- Test 3: By ID (lyrics.paxsenix.org) ---");
  await getLyricsFromSearchBase(TEST_TRACK_ID);
  console.log("\n--- Test 4: By ID, TTML (lyrics.paxsenix.org) ---");
  await getLyricsFromSearchBase(TEST_TRACK_ID, { ttml: true });
}

async function runAppleMusicSearchTest(query) {
  console.log("=== Apple Music Search Test (lyrics.paxsenix.org) ===");
  await searchAppleMusic(query);
}

async function runAppleMusicApiSearchTest(query) {
  console.log("=== Apple Music Search Test (api.paxsenix.org) ===");
  await searchAppleMusicApi(query);
}

async function runDeezerLyricsTest(id) {
  console.log("=== Deezer Lyrics Test ===");
  await getDeezerLyrics(id);
}

async function runTidalDownloadTest(url) {
  console.log("=== Tidal Download Test (paxsenix) ===");
  console.log("\n--- Default quality ---");
  await downloadTidal(url);
  console.log("\n--- LOSSLESS quality ---");
  await downloadTidal(url, { quality: "LOSSLESS" });
}

async function runTidalSearchTests(query) {
  console.log("=== Tidal Catalog Search Tests ===");
  console.log("\n--- Track search ---");
  await searchTidal(query, "track");
  console.log("\n--- Artist search ---");
  await searchTidal(query, "artist");
  console.log("\n--- Album search ---");
  await searchTidal(query, "album");
}

async function runTidalStreamTest(trackId, quality) {
  console.log("=== Tidal Stream Test ===");
  await getTidalStream(trackId, quality);
}

async function runTidalArtistTest(artistId) {
  console.log("=== Tidal Artist Details Test ===");
  await getTidalArtist(artistId);
}

async function runTidalAlbumTest(albumId) {
  console.log("=== Tidal Album Details Test ===");
  await getTidalAlbum(albumId);
}

async function runTidalEndpointConfigTest() {
  console.log("=== Tidal Endpoint Config Test ===");
  await getTidalEndpointConfig();
}

// ═════════════════════════════════════════════════════════════════════════════
// CLI ENTRY POINT
// ═════════════════════════════════════════════════════════════════════════════

const [,, mode, ...rest] = process.argv;

const err = (/** @type {Error} */ e) => console.error("Error:", e.message);

if (!mode || mode === "lyrics") {
  // Apple Music lyrics tests (original default)
  runLyricsTests().catch(err);

} else if (mode === "search") {
  // Apple Music catalog search (lyrics.paxsenix.org)
  runAppleMusicSearchTest(rest.join(" ") || TEST_SEARCH_QUERY).catch(err);

} else if (mode === "search-api") {
  // Apple Music catalog search (api.paxsenix.org)
  runAppleMusicApiSearchTest(rest.join(" ") || TEST_SEARCH_QUERY).catch(err);

} else if (mode === "lyrics-search-base") {
  const id   = rest[0] || TEST_TRACK_ID;
  const ttml = rest.includes("--ttml");
  getLyricsFromSearchBase(id, { ttml }).catch(err);

} else if (mode === "deezer-lyrics") {
  runDeezerLyricsTest(rest[0] || TEST_DEEZER_TRACK_ID).catch(err);

} else if (mode === "tidal") {
  // Paxsenix Tidal download
  runTidalDownloadTest(rest[0] || TEST_TIDAL_TRACK_URL).catch(err);

} else if (mode === "tidal-search") {
  // Tidal catalog search (index.js mirrors)
  const query = rest.join(" ") || TEST_SEARCH_QUERY;
  runTidalSearchTests(query).catch(err);

} else if (mode === "tidal-stream") {
  // Tidal stream manifest fetch
  const trackId = rest[0] || TEST_TIDAL_TRACK_ID;
  const quality = (rest[1] || "LOSSLESS").toUpperCase();
  runTidalStreamTest(trackId, quality).catch(err);

} else if (mode === "tidal-artist") {
  // Tidal artist details
  runTidalArtistTest(rest[0] || TEST_TIDAL_ARTIST_ID).catch(err);

} else if (mode === "tidal-album") {
  // Tidal album details + tracklist
  runTidalAlbumTest(rest[0] || TEST_TIDAL_ALBUM_ID).catch(err);

} else if (mode === "tidal-config") {
  // Tidal uptime / endpoint config sources
  runTidalEndpointConfigTest().catch(err);

} else if (mode === "all") {
  const query = rest.join(" ") || TEST_SEARCH_QUERY;
  runLyricsTests()
    .then(() => runAppleMusicSearchTest(query))
    .then(() => runAppleMusicApiSearchTest(query))
    .then(() => runDeezerLyricsTest(TEST_DEEZER_TRACK_ID))
    .then(() => runTidalDownloadTest(TEST_TIDAL_TRACK_URL))
    .then(() => runTidalSearchTests(query))
    .then(() => runTidalStreamTest(TEST_TIDAL_TRACK_ID, "LOSSLESS"))
    .then(() => runTidalArtistTest(TEST_TIDAL_ARTIST_ID))
    .then(() => runTidalAlbumTest(TEST_TIDAL_ALBUM_ID))
    .then(() => runTidalEndpointConfigTest())
    .catch(err);

} else {
  console.log(`Usage:
  ── Apple Music (paxsenix) ──────────────────────────────────────────────────
  node pax-apple.js lyrics                                # Lyrics by URL, ID & search-base
  node pax-apple.js search <query>                        # Apple Music catalog search (lyrics.paxsenix.org)
  node pax-apple.js search-api <query>                   # Apple Music catalog search (api.paxsenix.org)
  node pax-apple.js lyrics-search-base <id>              # Lyrics via lyrics.paxsenix.org
  node pax-apple.js lyrics-search-base <id> --ttml       # Same, TTML format

  ── Deezer (paxsenix) ───────────────────────────────────────────────────────
  node pax-apple.js deezer-lyrics [id]                   # Deezer lyrics by track ID

  ── Tidal download (paxsenix) ───────────────────────────────────────────────
  node pax-apple.js tidal [url]                          # Download Tidal track (default + LOSSLESS)

  ── Tidal catalog (index.js mirrors) ────────────────────────────────────────
  node pax-apple.js tidal-search [query]                 # Track / artist / album search
  node pax-apple.js tidal-stream [trackId] [quality]    # Stream manifest (LOSSLESS/HIGH/LOW/HI_RES)
  node pax-apple.js tidal-artist [artistId]              # Artist details  (GET /artist/?f=)
  node pax-apple.js tidal-album  [albumId]               # Album + tracklist (GET /album/?id=)
  node pax-apple.js tidal-config                         # Live endpoint config (uptime sources)

  ── Run everything ──────────────────────────────────────────────────────────
  node pax-apple.js all [query]
  `);
}