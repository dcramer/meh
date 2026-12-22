import { forget } from './record.mjs';

const [report, scenarios] = process.argv.slice(2);
forget(report, scenarios.split(','));
