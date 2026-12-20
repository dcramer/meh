import { homedir } from 'node:os';
import { join } from 'node:path';

export const npmOfThisComputer = () => ({ npm_config_cache: join(homedir(), '.npm'), npm_config_prefer_offline: 'true' });
