// These are local presentation preferences. Each version admits its exact field set.
const values = Object.freeze({
  theme: ['dark', 'light', 'system'],
  textSize: ['small', 'medium', 'large'],
  font: ['system', 'mono'],
  transcriptWidth: ['narrow', 'wide'],
});
const originalFlags = ['reducedMotion', 'sidebarCollapsed', 'enterToSend', 'showPredictions'];
const desktopFlags = ['autoPreviewFiles', 'notifyCompletion', 'notifyAttention', 'notificationSound'];
const originalKeys = [...Object.keys(values), ...originalFlags];
const currentKeys = [...originalKeys, ...desktopFlags];

function project(input, keys) {
  return Object.fromEntries(keys.map(key => [key, input[key]]));
}

export function selectPortablePreferences(preferences) {
  return project(preferences, currentKeys);
}

export function checkedPortablePreferences(input) {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw Error('Unsupported local preferences.');
  const extended = desktopFlags.some(key => Object.hasOwn(input, key));
  const keys = extended ? currentKeys : originalKeys;
  const flags = extended ? [...originalFlags, ...desktopFlags] : originalFlags;
  if (Object.keys(input).length !== keys.length || !keys.every(key => Object.hasOwn(input, key))
      || Object.entries(values).some(([key, choices]) => !choices.includes(input[key]))
      || flags.some(key => typeof input[key] !== 'boolean')) throw Error('Unsupported local preferences.');
  return project(input, keys);
}
