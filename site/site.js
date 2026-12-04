// Tickpane's website: two small conveniences. The pages work without this file.
//
// 1. The desktop clips play only while they are on screen, and not at all for
//    someone who asked their system for less motion. Each clip keeps its own
//    controls, and a clip you pause stays paused.
// 2. The Download button points at the releases page. This asks GitHub for the
//    newest release, points the button straight at its setup file, and shows
//    the version and size under it. If GitHub does not answer, the button
//    stays as it is.
(function () {
  "use strict";

  var REPO = "bostan7/tickpane";

  function playClipsOnScreen() {
    var calm = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (calm || !("IntersectionObserver" in window)) return;
    var watcher = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          var clip = entry.target;
          clip.onScreen = entry.isIntersecting;
          if (clip.onScreen && !clip.heldByVisitor) {
            var started = clip.play();
            if (started && started.catch) started.catch(function () {});
          } else if (!clip.onScreen && !clip.paused) {
            clip.pausedByPage = true;
            clip.pause();
          }
        });
      },
      { threshold: 0.4 }
    );
    Array.prototype.forEach.call(document.querySelectorAll("video.clip"), function (clip) {
      clip.muted = true;
      clip.addEventListener("pause", function () {
        // Every pause the page did not make is the visitor's, wherever the clip is.
        if (clip.pausedByPage) clip.pausedByPage = false;
        else clip.heldByVisitor = true;
      });
      clip.addEventListener("play", function () {
        clip.heldByVisitor = false;
      });
      watcher.observe(clip);
    });
  }

  function pointAtNewestSetup() {
    var button = document.getElementById("download");
    var note = document.getElementById("download-note");
    if (!button || !window.fetch) return;
    var downloads = "https://github.com/" + REPO + "/releases/download/";
    fetch("https://api.github.com/repos/" + REPO + "/releases/latest", {
      headers: { Accept: "application/vnd.github+json" },
    })
      .then(function (answer) {
        return answer.ok ? answer.json() : null;
      })
      .then(function (release) {
        if (!release || !Array.isArray(release.assets)) return;
        // Only this repository's own setup file, on GitHub's download address.
        var setup = release.assets.filter(function (asset) {
          return (
            /^Tickpane_\d+\.\d+\.\d+_x64-setup\.exe$/.test(asset.name) &&
            String(asset.browser_download_url).indexOf(downloads) === 0
          );
        })[0];
        if (!setup) return;
        button.href = setup.browser_download_url;
        var version = String(release.tag_name || "").replace(/^v/, "");
        if (note && /^\d+\.\d+\.\d+$/.test(version) && setup.size > 0) {
          note.textContent =
            "Version " + version + " · " + (setup.size / 1048576).toFixed(1) + " MB · Windows 11 · Free and open source";
        }
      })
      .catch(function () {});
  }

  playClipsOnScreen();
  pointAtNewestSetup();
})();
