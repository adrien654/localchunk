import * as fs from 'node:fs';
import * as path from 'node:path';
import { pathToFileURL } from 'node:url';
import { writeFileAtomic } from './fsSafe';
import { mcAtLeast } from './versions';

/**
 * Protection du PC contre un joueur connecté. Un joueur n'atteint que Minecraft : la voie d'entrée la plus
 * grave serait donc une faille du serveur lui-même, comme Log4Shell (CVE-2021-44228, un simple message
 * dans le chat fait charger du code distant). « formatMsgNoLookups » n'agit qu'à partir de log4j 2.10
 * (Minecraft 1.17) : les versions plus anciennes ont besoin d'une configuration log4j sans « lookups ».
 */
const JVM = [
  '-Dlog4j2.formatMsgNoLookups=true',
  // Toutes versions, mods compris : Java refuse de fabriquer des objets reçus d'un annuaire distant.
  '-Djdk.jndi.object.factoriesFilter=!*',
  '-Dcom.sun.jndi.ldap.object.trustURLCodebase=false',
  '-Dcom.sun.jndi.rmi.object.trustURLCodebase=false',
  '-Dcom.sun.jndi.cosnaming.object.trustURLCodebase=false',
  '-Dcom.sun.jndi.ldap.object.trustSerialData=false',
];

/** Même présentation que la configuration d'origine de Minecraft (l'app lit la console). */
function log4jXml(msg: string, filter: string): string {
  const layout = '<PatternLayout pattern="[%d{HH:mm:ss}] [%t/%level]: ' + msg + '%n"/>';
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<Configuration status="WARN">',
    '  <Appenders>',
    '    <Console name="SysOut" target="SYSTEM_OUT">' + layout + '</Console>',
    '    <RollingRandomAccessFile name="File" fileName="logs/latest.log" filePattern="logs/%d{yyyy-MM-dd}-%i.log.gz">',
    '      ' + layout,
    '      <Policies><TimeBasedTriggeringPolicy/><OnStartupTriggeringPolicy/></Policies>',
    '    </RollingRandomAccessFile>',
    '  </Appenders>',
    '  <Loggers>',
    '    <Root level="info">',
    '      <filters>' + filter + '<MarkerFilter marker="NETWORK_PACKETS" onMatch="DENY" onMismatch="NEUTRAL"/></filters>',
    '      <AppenderRef ref="SysOut"/>',
    '      <AppenderRef ref="File"/>',
    '    </Root>',
    '  </Loggers>',
    '</Configuration>',
    '',
  ].join('\n');
}

/** Vanilla et Fabric gardent le log4j d'origine de Mojang ; Paper, Purpur, Forge et NeoForge ont leur propre configuration. */
export function needsLog4jConfig(type: string, mc: string): 'filter' | 'nolookups' | null {
  if ((type !== 'vanilla' && type !== 'fabric') || mcAtLeast(mc, '1.17') || !mcAtLeast(mc, '1.7')) return null;
  return mcAtLeast(mc, '1.12') ? 'nolookups' : 'filter';
}

/** Arguments Java de sécurité. Le fichier est réécrit à chaque démarrage, hors du dossier du serveur. */
export async function jvmGuard(type: string, mc: string, dir: string): Promise<string[]> {
  const mode = needsLog4jConfig(type, mc);
  if (!mode) return [...JVM];
  const file = path.join(dir, 'log4j2-' + mode + '.xml');
  const xml = mode === 'nolookups' ? log4jXml('%msg{nolookups}', '') : log4jXml('%msg', '<RegexFilter regex="(?s).*\\$\\{[^}]*\\}.*" onMatch="DENY" onMismatch="NEUTRAL"/>');
  await writeFileAtomic(file, xml);
  return [...JVM, '-Dlog4j.configurationFile=' + pathToFileURL(file).href];
}

/** « @fichier » n'existe qu'à partir de Java 9 : avec Java 8 (Fabric 1.14 à 1.16.5), les arguments sont passés un par un. */
export function javaArgsFile(file: string, javaMajor: number, dir: string): string[] {
  if (javaMajor >= 9) return [`@${file}`];
  return fs.readFileSync(path.join(dir, file), 'utf8').split(/\r?\n/).filter(Boolean).map((l) => l.replace(/^"(.*)"$/, '$1'));
}
