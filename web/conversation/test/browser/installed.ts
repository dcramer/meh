const INSTALLED = process.platform === "darwin" ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome";

export const CHROME = process.env.CHROME || INSTALLED;
