// Every text the page shows is here, so that it can be translated later.
export const strings = {
  productName: "signxline",
  version: (version: string) => `Version ${version}`,
  // Must be true in a build without updates too.
  privacy: "Nothing leaves this computer, except when the app checks for updates.",
  autoCheck: "Check for updates automatically",
  loadFailed: "The settings could not be loaded. Please start the app again.",
  saveFailed: "The setting could not be saved.",
} as const;
