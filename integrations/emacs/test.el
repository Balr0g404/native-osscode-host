;;; test.el --- headless check of the Emacs integration  -*- lexical-binding: t; -*-
;;
;; OSSCODE_LSP=... OSSCODE_RUNTIME=... OSSCODE_FIXTURE=... emacs --batch -Q -l test.el
;;
;; A real native-osscode-lsp and a fixture extension: eglot gives the
;; features, and osscode.el answers the questions the extension asks.

(require 'cl-lib)
(add-to-list 'load-path (file-name-directory (or load-file-name buffer-file-name)))
(require 'osscode)

(defvar failures nil)
(defun check (name ok &optional detail)
  (if ok (message "ok   %s" name)
    (message "FAIL %s %S" name detail)
    (push name failures)))

(defun env (name)
  (or (getenv name) (error "%s is not set" name)))

;; The fixture as an installed extension that starts with the editor.
(let* ((root (make-temp-file "osscode-emacs" t))
       (extension (expand-file-name "extensions/fixture.language-features" root)))
  (make-directory extension t)
  (dolist (name '("extension.js" "package.json"))
    (copy-file (expand-file-name name (env "OSSCODE_FIXTURE")) (expand-file-name name extension)))
  (with-temp-file (expand-file-name "package.json" extension)
    (insert-file-contents (expand-file-name "package.json" (env "OSSCODE_FIXTURE")))
    (goto-char (point-min))
    (while (search-forward "onCommand:languageFeatures.lint" nil t)
      (replace-match "*" t t)))

  (copy-directory (expand-file-name "../webviews" (env "OSSCODE_FIXTURE"))
                  (expand-file-name "extensions/fixture.webviews" root))

  (osscode-setup :server (env "OSSCODE_LSP") :runtime (env "OSSCODE_RUNTIME")
                 :extensions-dir (expand-file-name "extensions" root)
                 :modes '((text-mode :language-id "plaintext")))

  (let* ((file (expand-file-name "a.txt" root))
         (default-directory root)
         (asked nil))
    (with-temp-file file (insert "hello"))
    (find-file file)
    (text-mode)
    (let ((eglot-sync-connect t)
          (eglot-autoshutdown t))
      (eglot '(text-mode) (cons 'transient root) 'eglot-lsp-server
             (append osscode--server-command nil) '("plaintext"))
      (let ((server (eglot-current-server)))
        (check "the server starts" server)
        (let ((waited 0))
          (while (and (not (eglot-current-server)) (< waited 100))
            (accept-process-output nil 0.1) (cl-incf waited)))
        (setq server (eglot-current-server))
        (check "it says it asks the person"
               (eq t (plist-get (plist-get (plist-get (eglot--capabilities server) :experimental) :osscode) :asks))
               (plist-get (eglot--capabilities server) :experimental))
        ;; A feature, through eglot.
        (accept-process-output nil 1)
        (eglot-format-buffer)
        (check "formatting by the extension changed the buffer"
               (string-match-p "HELLO" (buffer-string)) (buffer-string))
        ;; The questions, answered by scripted choices in place of a person.
        (cl-letf (((symbol-function 'read-string)
                   (lambda (prompt &rest _) (push (cons 'input prompt) asked) "Ada"))
                  ((symbol-function 'completing-read)
                   (lambda (prompt collection &rest _)
                     (push (cons 'choose prompt) asked)
                     (if (string-match-p "Sure\\?" prompt) "Yes" "beta"))))
          (let ((result (jsonrpc-request server :workspace/executeCommand
                                         (list :command "languageFeatures.ask" :arguments []))))
            (check "the extension got the typed text" (equal (plist-get result :name) "Ada") result)
            (check "the extension got the picked item" (equal (plist-get result :pick) "beta") result)
            (check "the extension got the pressed button" (equal (plist-get result :button) "Yes") result)
            (check "each question named the extension"
                   (and (= (length asked) 3)
                        (cl-every (lambda (entry) (string-match-p "language-features" (cdr entry))) asked))
                   asked)))
        ;; A command the editor has not got: the extension is told so.
        (let ((result (jsonrpc-request server :workspace/executeCommand
                                       (list :command "languageFeatures.unknownCommand" :arguments []))))
          (check "an unknown editor command reaches the extension as such"
                 (and (stringp result) (string-match-p "no.such.command" result)) result))
        ;; A webview: eglot opens it in the browser.
        (let* ((opened nil)
               (browse-url-browser-function (lambda (url &rest _) (push url opened)))
               (waited 0))
          (jsonrpc-request server :workspace/executeCommand
                           (list :command "webviews.run" :arguments ["open"]))
          (while (and (not opened) (< waited 50))
            (accept-process-output nil 0.1) (cl-incf waited))
          (check "a webview opens in the browser"
                 (and opened (string-match-p "\\`http://127\\.0\\.0\\.1:[0-9]+/[0-9a-f]+/\\'" (car opened)))
                 opened))
        ;; Giving up is a dismissal, not a failure.
        (cl-letf (((symbol-function 'read-string) (lambda (&rest _) (signal 'quit nil)))
                  ((symbol-function 'completing-read) (lambda (&rest _) (signal 'quit nil))))
          (let ((result (jsonrpc-request server :workspace/executeCommand
                                         (list :command "languageFeatures.ask" :arguments []))))
            (check "dismissed questions leave the extension with nothing"
                   (cl-every (lambda (key) (memq (plist-get result key) '(nil :json-null)))
                             '(:name :pick :button))
                   result)))
        (ignore-errors (eglot-shutdown server))))
    (delete-directory root t)))

(if failures
    (progn (message "%d failed" (length failures)) (kill-emacs 1))
  (message "all passed"))
