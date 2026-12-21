(() => {
  'use strict';
  const search = document.querySelector('.table-search');
  if (search) search.addEventListener('input', () => {
    const query = search.value.toLocaleLowerCase().trim();
    let count = 0;
    document.querySelectorAll('.data-table tbody tr').forEach(row => { row.hidden = !row.textContent.toLocaleLowerCase().includes(query); if (!row.hidden) count++; });
    document.getElementById('row-count').textContent = count + ' rows';
    document.querySelector('.no-results').hidden = count !== 0;
  });
  const slides = Array.from(document.querySelectorAll('.slide'));
  let slide = 0;
  const showSlide = value => {
    slide = Math.max(0, Math.min(slides.length - 1, value));
    slides.forEach((element,index) => { element.hidden = index !== slide; });
    document.querySelector('.slide-position').textContent = (slide + 1) + ' / ' + slides.length;
    document.querySelector('.slide-prev').disabled = slide === 0;
    document.querySelector('.slide-next').disabled = slide === slides.length - 1;
  };
  if (slides.length) {
    document.querySelector('.slide-prev').addEventListener('click', () => showSlide(slide - 1));
    document.querySelector('.slide-next').addEventListener('click', () => showSlide(slide + 1));
    showSlide(0);
  }
  const stage = document.querySelector('.motion-stage');
  if (stage) {
    const scenes = Array.from(stage.querySelectorAll('.motion-scene'));
    const durations = scenes.map(scene => Number(scene.dataset.duration));
    const duration = Number(stage.dataset.duration);
    const timeline = document.querySelector('.motion-timeline');
    const button = document.querySelector('.motion-toggle');
    const output = document.querySelector('.motion-time');
    const preference = window.matchMedia('(prefers-reduced-motion: reduce)');
    let seconds = 0, playing = false, request = 0, startedAt = 0;
    const timeLabel = value => Math.floor(value / 60) + ':' + String(Math.floor(value % 60)).padStart(2,'0');
    const draw = value => {
      seconds = Math.max(0, Math.min(duration, Number.isFinite(value) ? value : 0));
      let start = 0, active = scenes.length - 1;
      for (let index = 0; index < scenes.length; index++) { if (seconds < start + durations[index] || index === scenes.length - 1) { active = index; break; } start += durations[index]; }
      const local = Math.max(0, seconds - start), progress = local / durations[active];
      scenes.forEach((scene,index) => {
        scene.hidden = index !== active;
        const reveal = index === active ? (preference.matches ? 1 : Math.min(1, .14 + local * 1.7)) : 0;
        const copy = scene.querySelector('[data-motion-copy]');
        copy.style.opacity = String(preference.matches ? 1 : reveal);
        copy.style.transform = 'translateY(' + (preference.matches ? 0 : (1-reveal)*18) + 'px)';
        scene.querySelector('[data-motion-orbit]').setAttribute('transform','rotate(' + (preference.matches ? 0 : progress*120) + ' 620 170)');
        scene.querySelectorAll('[data-motion-bar]').forEach(bar => {
          const height = Number(bar.dataset.height) * reveal, base = Number(bar.dataset.base);
          bar.setAttribute('height', String(height));
          bar.setAttribute('y', String(bar.dataset.negative === 'true' ? base : base-height));
        });
        scene.querySelectorAll('[data-motion-line]').forEach(line => { line.style.strokeDasharray = '1'; line.style.strokeDashoffset = String(1-reveal); });
        scene.querySelectorAll('[data-motion-point]').forEach(point => { point.style.opacity = String(reveal); });
        scene.querySelectorAll('.motion-decoration span').forEach((shape,index) => { shape.style.transform = 'scaleY(' + (.3 + reveal*.7) + ') translateY(' + (preference.matches ? 0 : Math.sin(progress*Math.PI*2+index)*8) + 'px)'; });
      });
      stage.dataset.time = seconds.toFixed(4);
      timeline.value = String(seconds);
      output.textContent = timeLabel(seconds) + ' / ' + timeLabel(duration);
    };
    const pause = () => {
      playing = false; cancelAnimationFrame(request); request = 0;
      button.textContent = '▶ Play'; button.setAttribute('aria-label','Play motion');
    };
    const tick = now => {
      if (!playing) return;
      draw((now-startedAt)/1000);
      if (seconds >= duration) pause(); else request = requestAnimationFrame(tick);
    };
    const play = () => {
      if (playing) return;
      if (seconds >= duration) draw(0);
      playing = true; startedAt = performance.now()-seconds*1000;
      button.textContent = 'Ⅱ Pause'; button.setAttribute('aria-label','Pause motion');
      request = requestAnimationFrame(tick);
    };
    const seek = value => { pause(); draw(value); };
    window.museMotion = Object.freeze({duration,seek,play,pause});
    button.addEventListener('click', () => playing ? pause() : play());
    timeline.addEventListener('input', () => seek(Number(timeline.value)));
    document.querySelector('.motion-restart').addEventListener('click', () => seek(0));
    preference.addEventListener('change', () => { pause(); draw(seconds); });
    document.addEventListener('visibilitychange', () => { if (document.hidden) pause(); });
    document.addEventListener('keydown', event => {
      if (/^(INPUT|TEXTAREA|BUTTON|SELECT)$/.test(event.target.tagName) || event.target.isContentEditable || event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.code === 'Space') { event.preventDefault(); playing ? pause() : play(); }
      else if (event.key === 'ArrowRight') { event.preventDefault(); seek(seconds+1); }
      else if (event.key === 'ArrowLeft') { event.preventDefault(); seek(seconds-1); }
    });
    draw(0);
  }
  if (slides.length) document.addEventListener('keydown', event => {
    if (/^(INPUT|TEXTAREA|SELECT)$/.test(event.target.tagName) || event.target.isContentEditable || event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.key === 'ArrowRight') { event.preventDefault(); showSlide(slide+1); }
    if (event.key === 'ArrowLeft') { event.preventDefault(); showSlide(slide-1); }
  });
})();