/* ALLAGAN EYE STATS (log.allaganeye.cc) — minimal dependency-free site behaviour. */
(function () {
  "use strict";

  /* 1. Mobile navigation drawer ------------------------------------------ */
  var navToggle = document.querySelector(".nav-toggle");
  var siteNav = document.getElementById("site-nav");

  function setNavOpen(open) {
    if (!navToggle || !siteNav) return;
    siteNav.classList.toggle("open", open);
    navToggle.setAttribute("aria-expanded", String(open));
    navToggle.setAttribute("aria-label", open ? "メニューを閉じる" : "メニューを開く");
  }

  if (navToggle && siteNav) {
    navToggle.addEventListener("click", function () {
      setNavOpen(!siteNav.classList.contains("open"));
    });

    siteNav.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () {
        setNavOpen(false);
      });
    });

    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && siteNav.classList.contains("open")) {
        setNavOpen(false);
        navToggle.focus();
      }
    });
  }

  /* 2. Per-page table of contents & scroll-spy --------------------------- */
  var tocContainer = document.getElementById("page-toc");
  var tocList = document.getElementById("page-toc-list");
  var mainContent = document.getElementById("main");

  if (tocContainer && tocList && mainContent) {
    var headings = Array.prototype.slice.call(
      mainContent.querySelectorAll("h2[id], h3[id]")
    );

    if (headings.length > 0) {
      var fragment = document.createDocumentFragment();
      var linkById = {};

      headings.forEach(function (heading) {
        var li = document.createElement("li");
        li.className = "toc-" + heading.tagName.toLowerCase();

        var a = document.createElement("a");
        a.href = "#" + heading.id;
        a.textContent = heading.textContent.trim();

        li.appendChild(a);
        fragment.appendChild(li);
        linkById[heading.id] = a;
      });

      tocList.appendChild(fragment);
      tocContainer.hidden = false;

      if ("IntersectionObserver" in window) {
        var activeId = headings[0].id;
        var setActive = function (id) {
          if (!linkById[id]) return;
          Object.keys(linkById).forEach(function (key) {
            linkById[key].classList.toggle("toc-active", key === id);
          });
        };
        setActive(activeId);

        var observer = new IntersectionObserver(
          function (entries) {
            var visible = entries.filter(function (entry) {
              return entry.isIntersecting;
            });
            if (visible.length > 0) {
              visible.sort(function (a, b) {
                return a.boundingClientRect.top - b.boundingClientRect.top;
              });
              activeId = visible[0].target.id;
              setActive(activeId);
            }
          },
          { rootMargin: "-76px 0px -65% 0px", threshold: 0 }
        );

        headings.forEach(function (h) {
          observer.observe(h);
        });
      }
    }
  }

  /* 3. One-click copy buttons -------------------------------------------- */
  function fallbackCopy(text) {
    var textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.left = "-9999px";
    document.body.appendChild(textarea);
    textarea.select();
    var ok = false;
    try {
      ok = document.execCommand("copy");
    } catch (_) {
      ok = false;
    }
    document.body.removeChild(textarea);
    return ok;
  }

  document.querySelectorAll("[data-copy-target]").forEach(function (btn) {
    var originalLabel = btn.textContent;
    var timerId = null;

    btn.addEventListener("click", function () {
      var targetId = btn.getAttribute("data-copy-target");
      var target = targetId ? document.getElementById(targetId) : null;
      if (!target) return;

      var text = target.textContent.trim();
      var announce = function (ok) {
        if (timerId) window.clearTimeout(timerId);
        btn.textContent = ok ? "コピーしました ✓" : "コピー失敗";
        btn.classList.toggle("copied", ok);
        var statusId = btn.getAttribute("data-copy-status");
        if (statusId) {
          var statusEl = document.getElementById(statusId);
          if (statusEl) {
            statusEl.textContent = ok
              ? "クリップボードにコピーしました。"
              : "コピーに失敗しました。手動で選択してコピーしてください。";
          }
        }
        timerId = window.setTimeout(function () {
          btn.textContent = originalLabel;
          btn.classList.remove("copied");
        }, 2200);
      };

      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(
          function () {
            announce(true);
          },
          function () {
            announce(fallbackCopy(text));
          }
        );
      } else {
        announce(fallbackCopy(text));
      }
    });
  });

  /* 4. Open <details> targeted by URL hash ------------------------------- */
  function openHashDetails() {
    if (!window.location.hash || window.location.hash.length < 2) return;
    var id = decodeURIComponent(window.location.hash.slice(1));
    var el = document.getElementById(id);
    if (!el) return;
    if (el.tagName === "DETAILS") {
      el.open = true;
    }
    var parentDetails = el.closest ? el.closest("details") : null;
    if (parentDetails) {
      parentDetails.open = true;
    }
  }

  openHashDetails();
  window.addEventListener("hashchange", openHashDetails);
})();
