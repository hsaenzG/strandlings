// All backend URLs go through here so the same pages work on the local server (same origin) and on AWS (API Gateway).
export const apiUrl = (path) => ((globalThis.STRANDLINGS && globalThis.STRANDLINGS.api) || '') + path;
export const eventsConfig = () => (globalThis.STRANDLINGS && globalThis.STRANDLINGS.events) || null;
