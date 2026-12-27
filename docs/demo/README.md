# MuseBench founder demo

Open [the presentation](index.html) directly in Chrome or Edge. Keep the [bakery folder](bakery/index.html) beside it. Both pages work offline without a build. The bakery is fictional. Its sample order stays in memory and never sends customer information or takes payment.

Use **Left / Right** or **Page Up / Page Down** to navigate, **Home / End** to jump, **N** for speaker notes and **F** for full screen. Notes appear on the same display, so hide them before sharing. After interacting with the phone preview, use the footer arrows to return focus to the deck.

## Three-minute run

1. **0:00–0:15**  “A bakery owner has a menu, a weekend special and five minutes before opening. How far can she get on her own?”
2. **0:15–1:45**  Open a disposable copy of the bakery folder in MuseBench. Show the starting page. Ask the audience for a change or use the prompt below. Show the proposed change and check the prices.
3. **1:45–2:35**  Inspect the edited mobile layout. Add two croissants and a loaf. Review the $18.00 total and change one quantity. The presentation’s third slide runs the bundled starting page independently. If the live service stalls, clearly identify the switch to that offline example.
4. **2:35–3:00**  “Would you sponsor a pilot with ten businesses and help us see who comes back next week?” Compare independent completion and time to an accurate preview with each owner’s usual method. Record AI cost per completed offer and return use on the second weekend.

## Rehearsal prompt

> In index.html, make the croissant illustration about 12% larger while keeping its tips visible on mobile. Move the pickup note directly above the review button and shorten it to “Saturday pickup by noon.” Keep every price, quantity control and order calculation. Keep the sample entirely offline. Show me the changes before publishing anything.

## Checks before presenting

- Use a separate profile, a fresh copy of the bakery folder and a signed-in Muse Code session. Close unrelated chats and hide notifications. Verify voice permissions and account billing before using the microphone.
- Rehearse the actual edit, preview, order and recovery on the presentation machine. Use ten consecutive successful rehearsals as a target. Count a dropped draft or duplicate request as a failure.
- If the microphone fails, use the typed prompt. If remote service fails, show the local example and explain what the live edit would have changed. Use real agent activity only when available.
- To repeat the browser checks, run `node docs/demo/check.mjs` with Playwright available and its Chromium browser installed. Alternatively, set `PLAYWRIGHT_PATH` to the Playwright module folder and `CHROME_PATH` to a local Chrome executable. Set `DEMO_CAPTURE` to `docs/demo/proof` for local screenshots. The checks cover the presentation and sample order only.
