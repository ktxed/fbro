import { useCallback, type RefObject } from "react";
import { isLinux, isMac } from "../utils/platform";
import { isImageExt, isVideoExt, isAudioExt, isPdfExt, isHeicExt } from "./media";
import { isRemoteSourceId } from "../utils/sourceId";
import { HeicImage } from "./HeicImage";
import { PdfViewer } from "./PdfViewer";
import { ZoomableImage } from "./ZoomableImage";

export const IMAGE_DIRECT_LIMIT = 10 * 1024 * 1024; // 10 MiB — baseline when ludicrous mode is off

// Containers the embedded <video> cannot decode. macOS WebKit's AVFoundation
// has no Matroska demuxer; no supported webview plays AVI or WMV. The viewer
// shows a hint to open the file in mpv/VLC (also for remote fbro files, which
// are streamed to the player) above its hex preview.
const MAC_UNSUPPORTED_VIDEO_EXTS = new Set(["mkv"]);
const UNSUPPORTED_VIDEO_EXTS = new Set(["avi", "wmv", "mpg", "mpeg", "flv"]);

function isPlayableVideo(filename: string): boolean {
  return isVideoExt(filename) && !needsExternalPlayer(filename);
}

/** Video the embedded viewer cannot decode on this platform; offer an external player instead. */
export function needsExternalPlayer(filename: string): boolean {
  const ext = filename.split(".").pop()?.toLowerCase() ?? "";
  return UNSUPPORTED_VIDEO_EXTS.has(ext) || (isMac && MAC_UNSUPPORTED_VIDEO_EXTS.has(ext));
}

export function canUseDirect(
  isLocal: boolean,
  filename: string,
  fileSize: number | null,
  imageLimit: number = IMAGE_DIRECT_LIMIT,
  enableHeic2any = false,
  sourceId = "",
): boolean {
  // Remote fbro media streams over HTTP Range requests; other remote content
  // (images, PDFs) still goes through the chunked WebSocket path.
  if (!isLocal) {
    return isRemoteSourceId(sourceId) && (isPlayableVideo(filename) || isAudioExt(filename));
  }
  if (isPdfExt(filename) || isPlayableVideo(filename) || isAudioExt(filename)) return true;
  if (isImageExt(filename, enableHeic2any)) return fileSize !== null && fileSize < imageLimit;
  return false;
}

interface DirectFileViewerProps {
  imageLimit?: number;
  enableHeic2any?: boolean;
  path: string;
  filename: string;
  /** Override the file server port (defaults to reading from URL query params). */
  fsPort?: number;
  /** Per-process token authorising remote media streaming. */
  fsToken?: string;
  /** Source of the file; remote sources are streamed through the file server. */
  sourceId?: string;
  /** Shared playback target for audio and video keyboard controls. */
  mediaRef?: RefObject<HTMLMediaElement | null>;
}

export function DirectFileViewer({ path, filename, fsPort: fsPropPort, fsToken: fsPropToken, sourceId = "", mediaRef, imageLimit = IMAGE_DIRECT_LIMIT, enableHeic2any = false }: DirectFileViewerProps) {
  const setMediaRef = useCallback((element: HTMLMediaElement | null) => {
    if (mediaRef) mediaRef.current = element;
  }, [mediaRef]);
  // Serve all local files through the HTTP file server.
  // On Windows, paths don't start with / (e.g. C:/...) so we add one for valid URLs.
  // (localfile:// was used for images on Linux/macOS to avoid GStreamer intercepting
  // <video> elements, but GStreamer does not affect <img>, and localfile:// is not
  // supported by WebView2 on Windows without additional setup.)
  const fsPort = fsPropPort ?? Number(new URLSearchParams(window.location.search).get("fsport") ?? "0");
  const urlPath = (path.startsWith("/") ? path : `/${path}`)
    .split("/")
    .map(encodeURIComponent)
    .join("/");
  const fsToken = fsPropToken ?? new URLSearchParams(window.location.search).get("fstoken") ?? "";
  const url = isRemoteSourceId(sourceId)
    ? `http://127.0.0.1:${fsPort}/__remote_media__/${encodeURIComponent(fsToken)}/${encodeURIComponent(sourceId)}${urlPath}`
    : `http://127.0.0.1:${fsPort}${urlPath}`;

  if (isPdfExt(filename)) {
    // WebKitGTK does not ship a browser PDF plugin, so an application/pdf
    // <embed> is blank on Linux. Keep the native viewers on macOS/Windows and
    // provide the missing renderer where it is needed.
    return isLinux
      ? <PdfViewer url={url} filename={filename} />
      : <embed className="viewer__embed" src={url} type="application/pdf" />;
  }
  if (isVideoExt(filename)) {
    return (
      <div className="viewer__video-container">
        <video ref={setMediaRef} className="viewer__video" src={url} controls />
      </div>
    );
  }
  if (isAudioExt(filename)) {
    return <div className="viewer__audio-container">
      <audio ref={setMediaRef} src={url} controls aria-label={filename} data-testid="viewer-audio" />
    </div>;
  }
  // Image
  if (!isMac && isHeicExt(filename)) {
    if (!enableHeic2any) return <div className="viewer__image-container">
      <div className="viewer__image-notice">Enable HEIC/HEIF preview in Settings to view this image.</div>
    </div>;
    return <HeicImage filename={filename} source={url} maxBytes={imageLimit} />;
  }
  return <ZoomableImage src={url} alt={filename} />;
}
