package foxgarden;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import org.apache.maven.AbstractMavenLifecycleParticipant;
import org.apache.maven.MavenExecutionException;
import org.apache.maven.execution.MavenSession;
import org.apache.maven.model.Dependency;
import org.apache.maven.model.Plugin;
import org.apache.maven.model.PluginExecution;
import org.apache.maven.project.MavenProject;
import org.codehaus.plexus.util.xml.Xpp3Dom;

/**
 * Has a Maven build follow the project's settings in FoxGarden where its POM
 * says otherwise in a plugin's own configuration, which no property given on
 * the command line wins over. The POM itself stays as it is.
 *
 * The settings are the lines `name=value` of the file the property
 * `foxgarden.settings` names: `level`, `proc`, and any number of `path` and
 * `option`.
 */
public class ProjectSettings extends AbstractMavenLifecycleParticipant {
    private static final String JAVA = "org.apache.maven.plugins:maven-compiler-plugin";
    private static final String KOTLIN = "org.jetbrains.kotlin:kotlin-maven-plugin";

    @Override
    public void afterProjectsRead(MavenSession session) throws MavenExecutionException {
        String file = session.getUserProperties().getProperty("foxgarden.settings");
        if (file == null) {
            return;
        }
        List<String[]> settings = new ArrayList<>();
        try {
            for (String line : Files.readAllLines(new File(file).toPath(), StandardCharsets.UTF_8)) {
                String[] setting = line.split("=", 2);
                if (setting.length == 2) {
                    settings.add(setting);
                }
            }
        } catch (java.io.IOException error) {
            throw new MavenExecutionException("FoxGarden's settings cannot be read: " + file, error);
        }
        for (MavenProject project : session.getProjects()) {
            for (Plugin plugin : project.getBuild().getPlugins()) {
                if (JAVA.equals(plugin.getKey())) {
                    applyToJava(project, plugin, settings);
                } else if (KOTLIN.equals(plugin.getKey())) {
                    for (String level : all(settings, "level")) {
                        int target = Math.min(Integer.parseInt(level), newestTarget(plugin.getVersion()));
                        set(plugin, "jvmTarget", target == 8 ? "1.8" : String.valueOf(target));
                    }
                }
            }
        }
    }

    /** The newest release the Kotlin compiler of `version` compiles for. */
    private static int newestTarget(String version) {
        String[] parts = version == null ? new String[0] : version.split("[.-]");
        try {
            int minor = Integer.parseInt(parts[1]);
            if (Integer.parseInt(parts[0]) >= 2) {
                return 22 + minor;
            }
            return minor >= 9 ? (Integer.parseInt(parts[2]) >= 20 ? 21 : 20) : minor == 8 ? 19 : 17;
        } catch (RuntimeException unreadable) {
            return 21;
        }
    }

    private static void applyToJava(MavenProject project, Plugin plugin, List<String[]> settings) {
        for (String level : all(settings, "level")) {
            set(plugin, "release", level);
            set(plugin, "source", level);
            set(plugin, "target", level);
            for (String name : new String[] {"testRelease", "testSource", "testTarget"}) {
                replace(plugin, name, level);
            }
        }
        for (String proc : all(settings, "proc")) {
            set(plugin, "proc", proc);
        }
        for (String option : all(settings, "option")) {
            for (Xpp3Dom configuration : configurations(plugin)) {
                Xpp3Dom arguments = configuration.getChild("compilerArgs");
                if (arguments == null) {
                    arguments = new Xpp3Dom("compilerArgs");
                    configuration.addChild(arguments);
                }
                Xpp3Dom argument = new Xpp3Dom("arg");
                argument.setValue("-A" + option);
                arguments.addChild(argument);
            }
        }
        for (String path : all(settings, "path")) {
            // Where the POM names no processors, the compiler looks for them among
            // the dependencies.
            Dependency processor = new Dependency();
            processor.setGroupId("foxgarden.processor");
            processor.setArtifactId(new File(path).getName().replaceAll("[^A-Za-z0-9_.-]", "_"));
            processor.setVersion("0");
            processor.setScope("system");
            processor.setSystemPath(path);
            project.getDependencies().add(processor);
        }
    }

    /**
     * Sets `name` for the plugin and each of its executions, except for one that
     * has a value of its own: a second compilation, of a `module-info.java`, say.
     */
    private static void set(Plugin plugin, String name, String value) {
        String before = valueOf((Xpp3Dom) plugin.getConfiguration(), name);
        for (PluginExecution execution : plugin.getExecutions()) {
            String own = valueOf((Xpp3Dom) execution.getConfiguration(), name);
            boolean isMain = execution.getId() != null && execution.getId().startsWith("default-");
            if (own == null || own.equals(before) || isMain) {
                execution.setConfiguration(with((Xpp3Dom) execution.getConfiguration(), name, value));
            }
        }
        plugin.setConfiguration(with((Xpp3Dom) plugin.getConfiguration(), name, value));
    }

    /** Sets `name` where there is one. */
    private static void replace(Plugin plugin, String name, String value) {
        for (Xpp3Dom configuration : configurations(plugin)) {
            if (configuration.getChild(name) != null) {
                configuration.getChild(name).setValue(value);
            }
        }
    }

    private static List<Xpp3Dom> configurations(Plugin plugin) {
        List<Xpp3Dom> found = new ArrayList<>();
        plugin.setConfiguration(with((Xpp3Dom) plugin.getConfiguration(), null, null));
        found.add((Xpp3Dom) plugin.getConfiguration());
        for (PluginExecution execution : plugin.getExecutions()) {
            execution.setConfiguration(with((Xpp3Dom) execution.getConfiguration(), null, null));
            found.add((Xpp3Dom) execution.getConfiguration());
        }
        return found;
    }

    private static String valueOf(Xpp3Dom configuration, String name) {
        Xpp3Dom child = configuration == null ? null : configuration.getChild(name);
        return child == null ? null : child.getValue();
    }

    private static Xpp3Dom with(Xpp3Dom configuration, String name, String value) {
        Xpp3Dom changed = configuration == null ? new Xpp3Dom("configuration") : configuration;
        if (name != null) {
            Xpp3Dom child = changed.getChild(name);
            if (child == null) {
                child = new Xpp3Dom(name);
                changed.addChild(child);
            }
            child.setValue(value);
        }
        return changed;
    }

    private static List<String> all(List<String[]> settings, String name) {
        List<String> values = new ArrayList<>();
        for (String[] setting : settings) {
            if (setting[0].equals(name)) {
                values.add(setting[1]);
            }
        }
        return values;
    }
}
