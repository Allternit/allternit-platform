import { review } from './review.js';
const api = globalThis.browser ?? chrome;
api.action.onClicked.addListener((tab) => review(api, tab));
